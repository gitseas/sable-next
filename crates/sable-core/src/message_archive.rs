//! Client-only retention of decrypted message content and its revision history.
//!
//! The archive shares the account's encrypted SQLite database with search, but
//! its rows are not search documents and are never removed by index eviction or
//! redaction cleanup. Only the explicit purge RPC clears them.

use std::sync::atomic::Ordering;

use matrix_sdk::Room;
use matrix_sdk::deserialized_responses::TimelineEvent;
use matrix_sdk::event_cache::RoomEventCache;
use matrix_sdk::ruma::events::AnySyncTimelineEvent;
use matrix_sdk::ruma::events::relation::RelationType;
use matrix_sdk::ruma::serde::Raw;
use matrix_sdk::ruma::{OwnedEventId, OwnedRoomId, RoomId};
use sable_sql::{Statement, Value, statement};
use serde::Deserialize;
use serde_json::{Value as Json, json};
use tracing::warn;

use crate::SignedIn;
use crate::messages::edit_version;
use crate::protocol::{ArchivedMessageView, EditVersionView};
use crate::search::Store;

const SEEN: i64 = 1;
const REDACTED: i64 = 2;
#[cfg(not(target_family = "wasm"))]
const OPTIONS_FILE: &str = "message-archive.json";

type Result<T> = std::result::Result<T, String>;

#[derive(Clone, Copy, Debug, Default, serde::Deserialize, serde::Serialize)]
pub(crate) struct ArchiveOptions {
    pub(crate) retain_deleted: bool,
    pub(crate) record_edits: bool,
}

impl ArchiveOptions {
    fn enabled(self) -> bool {
        self.retain_deleted || self.record_edits
    }

    #[cfg(not(target_family = "wasm"))]
    async fn load(store_id: &str) -> Self {
        let path = std::path::Path::new(store_id).join(OPTIONS_FILE);
        match tokio::fs::read(path).await {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|error| {
                warn!("message archive options are invalid, keeping retention off: {error}");
                Self::default()
            }),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Self::default(),
            Err(error) => {
                warn!("message archive options could not be read, keeping retention off: {error}");
                Self::default()
            }
        }
    }

    #[cfg(not(target_family = "wasm"))]
    pub(crate) async fn save(self, store_id: &str) -> Result<()> {
        let path = std::path::Path::new(store_id).join(OPTIONS_FILE);
        let bytes = serde_json::to_vec(&self).map_err(|error| error.to_string())?;
        tokio::task::spawn_blocking(move || crate::store::write_atomic(&path, &bytes))
            .await
            .map_err(|error| error.to_string())?
            .map_err(|error| error.to_string())
    }
}

/// The account-specific context a cold Android push needs to write to the same
/// archive as the foreground session, without starting the web frontend.
#[derive(Clone)]
pub(crate) struct ArchiveContext {
    store_id: String,
    options: ArchiveOptions,
    store: std::sync::Arc<tokio::sync::OnceCell<Store>>,
}

impl ArchiveContext {
    #[cfg(not(target_family = "wasm"))]
    pub(crate) async fn open(store_id: &str) -> Option<Self> {
        let options = ArchiveOptions::load(store_id).await;
        options.enabled().then(|| Self {
            store_id: store_id.to_owned(),
            options,
            store: std::sync::Arc::new(tokio::sync::OnceCell::new()),
        })
    }

    pub(crate) async fn archive(&self, room: &Room, raw: &str) {
        let Ok(mut value) = serde_json::from_str::<Json>(raw) else {
            return;
        };
        // Push gateways do not have to include the timestamp. It is only a
        // fallback for that representation; fetched/synced events keep theirs.
        if value.get("origin_server_ts").is_none() {
            value["origin_server_ts"] = Json::from(crate::now_ms());
        }
        let Ok(raw) = Raw::<AnySyncTimelineEvent>::from_json_string(value.to_string()) else {
            return;
        };
        let event = TimelineEvent::from_plaintext(raw);
        let store = self
            .store
            .get_or_init(|| async { Store::open_account(&self.store_id).await })
            .await;
        let writer = ArchiveWriter {
            options: self.options,
        };
        if let Err(error) = writer.archive_event(store, room, &event).await {
            warn!(room_id = %room.room_id(), "cold message archive ingest failed: {error}");
        }
    }

    /// Watches the short sync a cold push performs. The caller keeps the guard
    /// until that sync has completely stopped.
    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn watch(
        &self,
        client: &matrix_sdk::Client,
    ) -> matrix_sdk::event_handler::EventHandlerDropGuard {
        let archive = self.clone();
        let handle = client.add_event_handler(move |raw: Raw<AnySyncTimelineEvent>, room: Room| {
            let archive = archive.clone();
            async move { archive.archive(&room, raw.json().get()).await }
        });
        client.event_handler_drop_guard(handle)
    }
}

#[derive(Debug, Deserialize)]
struct ArchiveEvent {
    event_id: String,
    sender: String,
    origin_server_ts: u64,
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    content: Json,
    #[serde(default)]
    unsigned: Json,
    #[serde(default)]
    redacts: Option<String>,
}

impl ArchiveEvent {
    fn read(event: &TimelineEvent) -> Option<Self> {
        event.raw().deserialize_as_unchecked::<Self>().ok()
    }

    fn replacement_target(&self) -> Option<&str> {
        (self.content.pointer("/m.relates_to/rel_type")?.as_str()? == "m.replace")
            .then(|| self.content.pointer("/m.relates_to/event_id")?.as_str())
            .flatten()
    }

    fn deletion(&self) -> Option<(Option<String>, Option<u64>)> {
        let redaction = self.unsigned.get("redacted_because")?;
        Some((
            redaction
                .get("sender")
                .and_then(Json::as_str)
                .map(str::to_owned),
            redaction.get("origin_server_ts").and_then(Json::as_u64),
        ))
    }

    fn redaction_target(&self) -> Option<&str> {
        self.content
            .get("redacts")
            .and_then(Json::as_str)
            .or(self.redacts.as_deref())
    }
}

#[derive(Debug)]
struct StoredMessage {
    event_id: String,
    sender: String,
    timestamp: u64,
    raw_content: String,
    deleted_by: Option<String>,
    deleted_at: Option<u64>,
}

#[derive(Debug)]
struct StoredEdit {
    event_id: String,
    editor: String,
    timestamp: u64,
    raw_content: String,
}

fn text(row: &[Value], column: usize) -> Option<&str> {
    row.get(column)?.as_str()
}

fn integer(row: &[Value], column: usize) -> Option<u64> {
    row.get(column)?.as_u64()
}

fn nullable(text: Option<&str>) -> Value {
    text.map_or(Value::Null, Value::from)
}

fn optional_timestamp(timestamp: Option<u64>) -> Value {
    timestamp.map_or(Value::Null, Value::from)
}

fn json_text(content: &Json) -> Result<String> {
    serde_json::to_string(content).map_err(|error| error.to_string())
}

fn message_parts(content: &Json) -> Option<(&str, &str, Option<&str>)> {
    let object = content.as_object().filter(|content| !content.is_empty())?;
    let msgtype = object.get("msgtype")?.as_str()?;
    let body = object.get("body")?.as_str()?;
    let formatted = object.get("formatted_body").and_then(Json::as_str);
    Some((msgtype, body, formatted))
}

fn state_statement(room_id: &RoomId, event_id: &str, state: i64) -> Statement {
    statement!(
        "INSERT INTO message_archive_ingest (room_id, event_id, state) VALUES (?1, ?2, ?3)
         ON CONFLICT (room_id, event_id) DO UPDATE SET state = max(state, excluded.state)",
        room_id.as_str(),
        event_id,
        state
    )
}

fn timeline_event(
    room_id: &RoomId,
    event_id: &str,
    sender: &str,
    timestamp: u64,
    raw_content: &str,
) -> Option<TimelineEvent> {
    let content = serde_json::from_str::<Json>(raw_content).ok()?;
    let raw = json!({
        "event_id": event_id,
        "room_id": room_id,
        "sender": sender,
        "origin_server_ts": timestamp,
        "type": "m.room.message",
        "content": content,
    });
    let raw = Raw::<AnySyncTimelineEvent>::from_json_string(raw.to_string()).ok()?;
    Some(TimelineEvent::from_plaintext(raw))
}

impl SignedIn {
    fn options(&self) -> ArchiveOptions {
        ArchiveOptions {
            retain_deleted: self
                .core()
                .settings
                .retain_deleted_messages
                .load(Ordering::Relaxed),
            record_edits: self
                .core()
                .settings
                .record_message_edit_history
                .load(Ordering::Relaxed),
        }
    }

    fn archive_enabled(&self) -> bool {
        self.options().enabled()
    }

    #[cfg(not(target_family = "wasm"))]
    async fn store_id(&self) -> String {
        self.core()
            .registered_store_id(&self.session().account_id)
            .await
            .unwrap_or_else(|| self.core().store_id.clone())
    }

    pub(crate) async fn restore_message_archive_options(&self) {
        #[cfg(not(target_family = "wasm"))]
        {
            let store_id = self.store_id().await;
            let options = ArchiveOptions::load(&store_id).await;
            self.core()
                .settings
                .retain_deleted_messages
                .store(options.retain_deleted, Ordering::Relaxed);
            self.core()
                .settings
                .record_message_edit_history
                .store(options.record_edits, Ordering::Relaxed);
        }
    }

    pub(crate) async fn set_message_archive_options(&self, options: ArchiveOptions) -> Result<()> {
        #[cfg(not(target_family = "wasm"))]
        {
            let store_id = self.store_id().await;
            options.save(&store_id).await?;
        }
        self.core()
            .settings
            .retain_deleted_messages
            .store(options.retain_deleted, Ordering::Relaxed);
        self.core()
            .settings
            .record_message_edit_history
            .store(options.record_edits, Ordering::Relaxed);
        self.prime_message_archive().await;
        Ok(())
    }

    /// Archives a decrypted sync event before a later redaction or edit can
    /// replace its representation in the SDK timeline.
    pub(crate) fn watch_message_archive(&self) {
        self.on_event({
            let session = self.clone();
            move |raw: Raw<AnySyncTimelineEvent>, room: Room| {
                let session = session.clone();
                async move {
                    if !session.archive_enabled() {
                        return;
                    }
                    let event = TimelineEvent::from_plaintext(raw);
                    session.archive_room_event(&room, &event).await;
                }
            }
        });
    }

    /// The event-cache path catches late decryption, pagination, and anything
    /// that arrived before the frontend applied its archive preferences.
    pub(crate) async fn archive_room_events(&self, room: &Room, events: &[TimelineEvent]) {
        if !self.archive_enabled() {
            return;
        }
        for event in events {
            self.archive_room_event(room, event).await;
        }
    }

    async fn archive_room_event(&self, room: &Room, event: &TimelineEvent) {
        // Priming can outlive the settings change that started it.
        if !self.archive_enabled() {
            return;
        }
        let store = self.search_store().await;
        let writer = ArchiveWriter {
            options: self.options(),
        };
        if let Err(error) = writer.archive_event(&store, room, event).await {
            warn!(room_id = %room.room_id(), "message archive ingest failed: {error}");
        }
    }

    pub(crate) async fn prime_message_archive(&self) {
        if !self.archive_enabled() {
            return;
        }
        let Some(event_cache) = self.client().event_cache() else {
            return;
        };
        for room in self.client().joined_rooms() {
            let Ok((cache, _handles)) = event_cache.room(room.room_id()).await else {
                continue;
            };
            let Ok(events) = cache.events().await else {
                continue;
            };
            self.archive_room_events(&room, &events).await;
        }
    }
}

struct ArchiveWriter {
    options: ArchiveOptions,
}

impl ArchiveWriter {
    async fn ingest_state(
        &self,
        store: &Store,
        room_id: &RoomId,
        event_id: &str,
    ) -> Result<Option<i64>> {
        let rows = store
            .rows(statement!(
                "SELECT state FROM message_archive_ingest WHERE room_id = ?1 AND event_id = ?2",
                room_id.as_str(),
                event_id
            ))
            .await
            .map_err(|error| error.to_string())?;
        Ok(rows
            .first()
            .and_then(|row| integer(row, 0))
            .and_then(|state| i64::try_from(state).ok()))
    }

    async fn archived_sender(
        &self,
        store: &Store,
        room_id: &RoomId,
        event_id: &str,
    ) -> Result<Option<String>> {
        let rows = store
            .rows(statement!(
                "SELECT sender FROM messages WHERE room_id = ?1 AND event_id = ?2",
                room_id.as_str(),
                event_id
            ))
            .await
            .map_err(|error| error.to_string())?;
        Ok(rows.first().and_then(|row| text(row, 0)).map(str::to_owned))
    }

    async fn archive_original(
        &self,
        store: &Store,
        room_id: &RoomId,
        event: &ArchiveEvent,
    ) -> Result<Option<String>> {
        if let Some(sender) = self
            .archived_sender(store, room_id, &event.event_id)
            .await?
        {
            return Ok(Some(sender));
        }
        if self
            .ingest_state(store, room_id, &event.event_id)
            .await?
            .is_some()
        {
            return Ok(None);
        }
        if event.kind != "m.room.message" || event.deletion().is_some() {
            return Ok(None);
        }
        let Some((msgtype, body, formatted)) = message_parts(&event.content) else {
            return Ok(None);
        };
        let raw = json_text(&event.content)?;
        store
            .run(vec![
                statement!(
                    "INSERT OR IGNORE INTO messages (
                        event_id, room_id, sender, origin_server_ts, msgtype,
                        original_body, original_formatted_body, raw_content_json
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                    event.event_id.as_str(),
                    room_id.as_str(),
                    event.sender.as_str(),
                    event.origin_server_ts,
                    msgtype,
                    body,
                    nullable(formatted),
                    raw
                ),
                state_statement(room_id, &event.event_id, SEEN),
            ])
            .await
            .map_err(|error| error.to_string())?;
        Ok(Some(event.sender.clone()))
    }

    async fn archive_redaction(
        &self,
        store: &Store,
        room_id: &RoomId,
        event: &ArchiveEvent,
    ) -> Result<()> {
        let Some(target) = event.redaction_target() else {
            return Ok(());
        };
        self.mark_deleted(
            store,
            room_id,
            target,
            Some(event.sender.as_str()),
            Some(event.origin_server_ts),
            Some(event.event_id.as_str()),
        )
        .await
    }

    async fn mark_deleted(
        &self,
        store: &Store,
        room_id: &RoomId,
        target: &str,
        deleted_by: Option<&str>,
        deleted_at: Option<u64>,
        redaction_event_id: Option<&str>,
    ) -> Result<()> {
        let mut statements = vec![
            statement!(
                "UPDATE messages SET is_deleted = 1,
                    deleted_by = coalesce(deleted_by, ?3),
                    deleted_at = coalesce(deleted_at, ?4)
                 WHERE room_id = ?1 AND event_id = ?2",
                room_id.as_str(),
                target,
                nullable(deleted_by),
                optional_timestamp(deleted_at)
            ),
            state_statement(room_id, target, REDACTED),
        ];
        if let Some(redaction) = redaction_event_id.filter(|id| *id != target) {
            statements.push(state_statement(room_id, redaction, REDACTED));
        }
        store
            .run(statements)
            .await
            .map_err(|error| error.to_string())?;
        Ok(())
    }

    async fn archive_edit(
        &self,
        store: &Store,
        room: &Room,
        parsed: &ArchiveEvent,
        target: &str,
    ) -> Result<()> {
        if self
            .ingest_state(store, room.room_id(), &parsed.event_id)
            .await?
            .is_some()
        {
            return Ok(());
        }
        let original_sender =
            if let Some(sender) = self.archived_sender(store, room.room_id(), target).await? {
                Some(sender)
            } else {
                let Some(original) = find_event(room, target).await else {
                    return Ok(());
                };
                let Some(original) = ArchiveEvent::read(&original) else {
                    return Ok(());
                };
                self.archive_original(store, room.room_id(), &original)
                    .await?
            };
        let Some(original_sender) = original_sender else {
            return Ok(());
        };
        if original_sender != parsed.sender {
            // A replacement is valid only from the original sender. Remember
            // the rejected event so a hostile edit is not retried on every sync.
            store
                .run(vec![state_statement(
                    room.room_id(),
                    &parsed.event_id,
                    SEEN,
                )])
                .await
                .map_err(|error| error.to_string())?;
            return Ok(());
        }
        let Some(new_content) = parsed.content.get("m.new_content") else {
            return Ok(());
        };
        let Some((_msgtype, body, formatted)) = message_parts(new_content) else {
            return Ok(());
        };
        let raw = json_text(&parsed.content)?;
        store
            .run(vec![
                statement!(
                    "INSERT OR IGNORE INTO message_edits (
                        edit_event_id, target_event_id, room_id, editor, origin_server_ts,
                        body, formatted_body, raw_content_json
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                    parsed.event_id.as_str(),
                    target,
                    room.room_id().as_str(),
                    parsed.sender.as_str(),
                    parsed.origin_server_ts,
                    body,
                    nullable(formatted),
                    raw
                ),
                state_statement(room.room_id(), &parsed.event_id, SEEN),
            ])
            .await
            .map_err(|error| error.to_string())?;
        Ok(())
    }

    async fn archive_related_edits(
        &self,
        store: &Store,
        room: &Room,
        event: &TimelineEvent,
        event_id: &str,
    ) {
        let client = room.client();
        let Some(event_cache) = client.event_cache() else {
            return;
        };
        let Ok((cache, _handles)) = event_cache.room(room.room_id()).await else {
            return;
        };
        let Ok(target) = OwnedEventId::try_from(event_id) else {
            return;
        };
        let replacements = cache
            .find_event_with_relations(&target, Some(vec![RelationType::Replacement]))
            .await
            .ok()
            .flatten()
            .map(|(_, replacements)| replacements)
            .unwrap_or_default();
        for replacement in replacements {
            self.archive_one(store, room, &replacement).await;
        }

        // A homeserver may bundle only the latest replacement with an original.
        // The relation lookup normally has it too; ingest is idempotent either way.
        let bundled = event
            .raw()
            .get_field::<Json>("unsigned")
            .ok()
            .flatten()
            .and_then(|unsigned| unsigned.pointer("/m.relations/m.replace").cloned())
            .and_then(|replacement| {
                Raw::<AnySyncTimelineEvent>::from_json_string(replacement.to_string())
                    .ok()
                    .map(TimelineEvent::from_plaintext)
            });
        if let Some(bundled) = bundled {
            self.archive_one(store, room, &bundled).await;
        }
    }

    async fn archive_one(&self, store: &Store, room: &Room, event: &TimelineEvent) {
        if !self.options.record_edits || event.kind.is_utd() {
            return;
        }
        let Some(parsed) = ArchiveEvent::read(event) else {
            return;
        };
        if parsed.kind != "m.room.message" {
            return;
        }
        let Some(target) = parsed.replacement_target() else {
            return;
        };
        if let Err(error) = self.archive_edit(store, room, &parsed, target).await {
            warn!(room_id = %room.room_id(), "related edit archive failed: {error}");
        }
    }

    async fn archive_event(&self, store: &Store, room: &Room, event: &TimelineEvent) -> Result<()> {
        if event.kind.is_utd() {
            return Ok(());
        }
        let Some(parsed) = ArchiveEvent::read(event) else {
            return Ok(());
        };
        let room_id = room.room_id();
        if parsed.kind == "m.room.redaction" {
            return self.archive_redaction(store, room_id, &parsed).await;
        }
        // Even a redacted encrypted envelope can record deletion metadata for
        // an original that an earlier push already retained.
        if parsed.deletion().is_some() {
            let (deleted_by, deleted_at) = parsed.deletion().unwrap_or((None, None));
            return self
                .mark_deleted(
                    store,
                    room_id,
                    &parsed.event_id,
                    deleted_by.as_deref(),
                    deleted_at,
                    None,
                )
                .await;
        }
        if parsed.kind != "m.room.message" {
            return Ok(());
        }
        if let Some(target) = parsed.replacement_target() {
            if self.options.record_edits {
                return self.archive_edit(store, room, &parsed, target).await;
            }
            return Ok(());
        }
        if parsed
            .content
            .as_object()
            .is_some_and(serde_json::Map::is_empty)
        {
            let (deleted_by, deleted_at) = parsed.deletion().unwrap_or((None, None));
            return self
                .mark_deleted(
                    store,
                    room_id,
                    &parsed.event_id,
                    deleted_by.as_deref(),
                    deleted_at,
                    None,
                )
                .await;
        }
        if self
            .ingest_state(store, room_id, &parsed.event_id)
            .await?
            .is_some()
        {
            return Ok(());
        }
        let archived = self.archive_original(store, room_id, &parsed).await?;
        if archived.is_some() && self.options.record_edits {
            self.archive_related_edits(store, room, event, &parsed.event_id)
                .await;
        }
        Ok(())
    }
}

impl SignedIn {
    #[cfg(test)]
    fn test_writer(&self) -> ArchiveWriter {
        ArchiveWriter {
            options: self.options(),
        }
    }

    #[cfg(test)]
    async fn archive_original(
        &self,
        store: &Store,
        room_id: &RoomId,
        event: &ArchiveEvent,
    ) -> Result<Option<String>> {
        self.test_writer()
            .archive_original(store, room_id, event)
            .await
    }

    #[cfg(test)]
    async fn mark_deleted(
        &self,
        store: &Store,
        room_id: &RoomId,
        target: &str,
        deleted_by: Option<&str>,
        deleted_at: Option<u64>,
        redaction_event_id: Option<&str>,
    ) -> Result<()> {
        self.test_writer()
            .mark_deleted(
                store,
                room_id,
                target,
                deleted_by,
                deleted_at,
                redaction_event_id,
            )
            .await
    }

    #[cfg(test)]
    async fn archive_event(&self, store: &Store, room: &Room, event: &TimelineEvent) -> Result<()> {
        self.test_writer().archive_event(store, room, event).await
    }

    async fn stored_message(
        &self,
        store: &Store,
        room_id: &RoomId,
        event_id: &str,
    ) -> Result<Option<StoredMessage>> {
        let rows = store
            .rows(statement!(
                "SELECT event_id, sender, origin_server_ts, raw_content_json,
                        deleted_by, deleted_at
                 FROM messages WHERE room_id = ?1 AND event_id = ?2",
                room_id.as_str(),
                event_id
            ))
            .await
            .map_err(|error| error.to_string())?;
        Ok(rows.first().and_then(|row| {
            Some(StoredMessage {
                event_id: text(row, 0)?.to_owned(),
                sender: text(row, 1)?.to_owned(),
                timestamp: integer(row, 2)?,
                raw_content: text(row, 3)?.to_owned(),
                deleted_by: text(row, 4).map(str::to_owned),
                deleted_at: integer(row, 5),
            })
        }))
    }

    async fn stored_edits(
        &self,
        store: &Store,
        room_id: &RoomId,
        target: &str,
    ) -> Result<Vec<StoredEdit>> {
        let rows = store
            .rows(statement!(
                "SELECT edit_event_id, editor, origin_server_ts, raw_content_json
                 FROM message_edits WHERE room_id = ?1 AND target_event_id = ?2
                 ORDER BY origin_server_ts, edit_event_id",
                room_id.as_str(),
                target
            ))
            .await
            .map_err(|error| error.to_string())?;
        Ok(rows
            .iter()
            .filter_map(|row| {
                Some(StoredEdit {
                    event_id: text(row, 0)?.to_owned(),
                    editor: text(row, 1)?.to_owned(),
                    timestamp: integer(row, 2)?,
                    raw_content: text(row, 3)?.to_owned(),
                })
            })
            .collect())
    }

    fn stored_timeline_event(room_id: &RoomId, event: &StoredMessage) -> Option<TimelineEvent> {
        timeline_event(
            room_id,
            &event.event_id,
            &event.sender,
            event.timestamp,
            &event.raw_content,
        )
    }

    fn stored_timeline_edit(room_id: &RoomId, event: &StoredEdit) -> Option<TimelineEvent> {
        timeline_event(
            room_id,
            &event.event_id,
            &event.editor,
            event.timestamp,
            &event.raw_content,
        )
    }

    pub(crate) async fn archived_edit_history(
        &self,
        room_id: &OwnedRoomId,
        event_id: &OwnedEventId,
    ) -> Vec<EditVersionView> {
        let store = self.search_store().await;
        let found = async {
            let original = self
                .stored_message(&store, room_id, event_id.as_str())
                .await?;
            let edits = self
                .stored_edits(&store, room_id, event_id.as_str())
                .await?;
            Ok::<_, String>((original, edits))
        }
        .await;
        let (Some(original), edits) = (match found {
            Ok(found) => found,
            Err(error) => {
                warn!("message archive history lookup failed: {error}");
                return Vec::new();
            }
        }) else {
            return Vec::new();
        };
        let original_id = original.event_id.clone();
        let original = Self::stored_timeline_event(room_id, &original);
        let mut versions: Vec<EditVersionView> = original
            .as_ref()
            .and_then(|event| edit_version(event, false))
            .into_iter()
            .collect();
        versions.extend(edits.iter().filter_map(|edit| {
            Self::stored_timeline_edit(room_id, edit)
                .as_ref()
                .and_then(|event| edit_version(event, true))
        }));
        versions.sort_by(|left, right| {
            (left.event_id != original_id, left.timestamp, &left.event_id).cmp(&(
                right.event_id != original_id,
                right.timestamp,
                &right.event_id,
            ))
        });
        versions
    }

    pub(crate) async fn archived_message(
        &self,
        room_id: &OwnedRoomId,
        event_id: &OwnedEventId,
    ) -> Option<ArchivedMessageView> {
        if !self
            .core()
            .settings
            .retain_deleted_messages
            .load(Ordering::Relaxed)
        {
            return None;
        }
        let store = self.search_store().await;
        let found = async {
            let original = self
                .stored_message(&store, room_id, event_id.as_str())
                .await?;
            let edits = self
                .stored_edits(&store, room_id, event_id.as_str())
                .await?;
            Ok::<_, String>((original, edits))
        }
        .await;
        let (Some(original), edits) = (match found {
            Ok(found) => found,
            Err(error) => {
                warn!("message archive lookup failed: {error}");
                return None;
            }
        }) else {
            return None;
        };
        let original_event = Self::stored_timeline_event(room_id, &original)?;
        let latest = edits
            .last()
            .and_then(|edit| Self::stored_timeline_edit(room_id, edit));
        let room = self.room(room_id).ok()?;
        let item = crate::view::standalone_item(self, &room, original_event, latest, None).await?;
        Some(ArchivedMessageView {
            content: Box::new(item.content),
            deleted_by: original.deleted_by,
            deleted_at: original.deleted_at,
        })
    }

    pub(crate) async fn clear_message_archive(&self) -> Result<()> {
        let store = self.search_store().await;
        // Keep content-free ingest markers as replay tombstones. Startup cache
        // priming must not repopulate an explicitly purged archive.
        store
            .run(vec![
                statement!("DELETE FROM message_edits"),
                statement!("DELETE FROM messages"),
            ])
            .await
            .map_err(|error| error.to_string())?;
        Ok(())
    }
}

async fn find_event(room: &Room, event_id: &str) -> Option<TimelineEvent> {
    let client = room.client();
    let cache = client.event_cache()?;
    let Ok((cache, _handles)) = cache.room(room.room_id()).await else {
        return None;
    };
    find_in_cache(&cache, event_id).await
}

async fn find_in_cache(cache: &RoomEventCache, event_id: &str) -> Option<TimelineEvent> {
    let event_id = OwnedEventId::try_from(event_id).ok()?;
    cache.find_event(&event_id).await.ok().flatten()
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use matrix_sdk::ruma::room_id;
    use matrix_sdk::test_utils::mocks::MatrixMockServer;
    use matrix_sdk_test::async_test;

    use super::*;
    use crate::protocol::TimelineItemContentView;

    fn event(id: &str, body: &str, timestamp: u64) -> TimelineEvent {
        let raw = json!({
            "event_id": id,
            "room_id": "!archive:example.org",
            "sender": "@alice:example.org",
            "origin_server_ts": timestamp,
            "type": "m.room.message",
            "content": {
                "msgtype": "m.text",
                "body": body,
                "format": "org.matrix.custom.html",
                "formatted_body": format!("<strong>{body}</strong>"),
            },
        });
        TimelineEvent::from_plaintext(
            Raw::<AnySyncTimelineEvent>::from_json_string(raw.to_string()).unwrap(),
        )
    }

    fn edit(id: &str, body: &str, timestamp: u64) -> TimelineEvent {
        let raw = json!({
            "event_id": id,
            "room_id": "!archive:example.org",
            "sender": "@alice:example.org",
            "origin_server_ts": timestamp,
            "type": "m.room.message",
            "content": {
                "msgtype": "m.text",
                "body": format!("* {body}"),
                "m.new_content": {
                    "msgtype": "m.text",
                    "body": body,
                    "format": "org.matrix.custom.html",
                    "formatted_body": format!("<strong>{body}</strong>"),
                },
                "m.relates_to": {
                    "rel_type": "m.replace",
                    "event_id": "$original",
                },
            },
        });
        TimelineEvent::from_plaintext(
            Raw::<AnySyncTimelineEvent>::from_json_string(raw.to_string()).unwrap(),
        )
    }

    async fn signed_in() -> (MatrixMockServer, matrix_sdk::Client, Arc<crate::Core>) {
        let server = MatrixMockServer::new().await;
        let client = server.client_builder().build().await;
        let (core, _events) = crate::test_support::signed_in_core(&server, client.clone()).await;
        (server, client, core)
    }

    #[async_test]
    async fn test_disabled_features_do_not_ingest_cache_events() {
        let (server, client, core) = signed_in().await;
        let session = core.signed_in().unwrap();
        let room_id = room_id!("!archive:example.org").to_owned();
        let room = server.sync_joined_room(&client, &room_id).await;
        let event = event("$original", "opt in first", 100);

        session.archive_room_event(&room, &event).await;

        let store = session.search_store().await;
        assert!(
            session
                .stored_message(&store, &room_id, "$original")
                .await
                .unwrap()
                .is_none()
        );
    }

    #[async_test]
    async fn test_an_original_and_its_deletion_metadata_survive_reingest() {
        let (_server, _client, core) = signed_in().await;
        let session = core.signed_in().unwrap();
        let store = session.search_store().await;
        let room_id = room_id!("!archive:example.org");
        let original = ArchiveEvent::read(&event("$original", "before deletion", 100)).unwrap();

        session
            .archive_original(&store, room_id, &original)
            .await
            .unwrap();
        session
            .mark_deleted(
                &store,
                room_id,
                "$original",
                Some("@moderator:example.org"),
                Some(500),
                Some("$redaction"),
            )
            .await
            .unwrap();
        let changed = ArchiveEvent::read(&event("$original", "redacted stub", 100)).unwrap();
        session
            .archive_original(&store, room_id, &changed)
            .await
            .unwrap();

        let stored = session
            .stored_message(&store, room_id, "$original")
            .await
            .unwrap()
            .unwrap();
        assert!(stored.raw_content.contains("before deletion"));
        assert!(!stored.raw_content.contains("redacted stub"));
        assert_eq!(stored.deleted_by.as_deref(), Some("@moderator:example.org"));
        assert_eq!(stored.deleted_at, Some(500));
    }

    #[async_test]
    async fn test_content_first_seen_after_its_redaction_is_not_archived() {
        let (_server, _client, core) = signed_in().await;
        let session = core.signed_in().unwrap();
        let store = session.search_store().await;
        let room_id = room_id!("!archive:example.org");
        session
            .mark_deleted(&store, room_id, "$original", None, None, None)
            .await
            .unwrap();
        let original = ArchiveEvent::read(&event("$original", "too late", 100)).unwrap();

        let archived = session
            .archive_original(&store, room_id, &original)
            .await
            .unwrap();

        assert_eq!(archived, None);
        assert!(
            session
                .stored_message(&store, room_id, "$original")
                .await
                .unwrap()
                .is_none()
        );
    }

    #[async_test]
    async fn test_event_ids_are_scoped_to_their_room() {
        let (server, client, core) = signed_in().await;
        let session = core.signed_in().unwrap();
        core.settings
            .record_message_edit_history
            .store(true, Ordering::Relaxed);
        let first_id = room_id!("!first:example.org").to_owned();
        let second_id = room_id!("!second:example.org").to_owned();
        let first = server.sync_joined_room(&client, &first_id).await;
        let second = server.sync_joined_room(&client, &second_id).await;
        let store = session.search_store().await;

        for (room, body, revised) in [
            (&first, "first", "first edited"),
            (&second, "second", "second edited"),
        ] {
            session
                .archive_event(&store, room, &event("$original", body, 100))
                .await
                .unwrap();
            session
                .archive_event(&store, room, &edit("$edit", revised, 200))
                .await
                .unwrap();
        }

        let original_id = OwnedEventId::try_from("$original").unwrap();
        for (room_id, expected) in [
            (&first_id, ["first", "first edited"]),
            (&second_id, ["second", "second edited"]),
        ] {
            let history = session.archived_edit_history(room_id, &original_id).await;
            assert_eq!(
                history
                    .iter()
                    .map(|version| version.body.as_str())
                    .collect::<Vec<_>>(),
                expected
            );
        }
    }

    #[async_test]
    async fn test_two_edits_and_the_deleted_latest_view_are_read_back_in_order() {
        let (server, client, core) = signed_in().await;
        let session = core.signed_in().unwrap();
        core.settings
            .retain_deleted_messages
            .store(true, Ordering::Relaxed);
        core.settings
            .record_message_edit_history
            .store(true, Ordering::Relaxed);
        let room_id = room_id!("!archive:example.org").to_owned();
        let original_id = OwnedEventId::try_from("$original").unwrap();
        let room = server.sync_joined_room(&client, &room_id).await;
        let store = session.search_store().await;

        session
            .archive_event(&store, &room, &event("$original", "one", 100))
            .await
            .unwrap();
        session
            .archive_event(&store, &room, &edit("$edit-1", "two", 200))
            .await
            .unwrap();
        session
            .archive_event(&store, &room, &edit("$edit-2", "three", 300))
            .await
            .unwrap();
        session
            .archive_event(&store, &room, &edit("$edit-1", "two", 200))
            .await
            .unwrap();
        session
            .mark_deleted(
                &store,
                &room_id,
                "$original",
                Some("@alice:example.org"),
                Some(400),
                Some("$redaction"),
            )
            .await
            .unwrap();

        let history = session.archived_edit_history(&room_id, &original_id).await;
        assert_eq!(
            history
                .iter()
                .map(|version| version.body.as_str())
                .collect::<Vec<_>>(),
            ["one", "two", "three"]
        );
        let archived = session
            .archived_message(&room_id, &original_id)
            .await
            .unwrap();
        let TimelineItemContentView::Message {
            body, html, edited, ..
        } = &*archived.content
        else {
            panic!("expected retained text");
        };
        assert_eq!(body, "three");
        assert!(html.contains("<strong>three</strong>"));
        assert!(edited);
        assert_eq!(archived.deleted_at, Some(400));

        session.clear_message_archive().await.unwrap();
        session
            .archive_event(&store, &room, &event("$original", "one", 100))
            .await
            .unwrap();
        session
            .archive_event(&store, &room, &edit("$edit-1", "two", 200))
            .await
            .unwrap();
        assert!(
            session
                .archived_edit_history(&room_id, &original_id)
                .await
                .is_empty()
        );
        assert!(
            session
                .archived_message(&room_id, &original_id)
                .await
                .is_none()
        );
    }
}
