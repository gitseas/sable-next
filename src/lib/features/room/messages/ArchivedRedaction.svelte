<script lang="ts">
  import type { ArchivedMessageView, MemberView, TimelineItemView } from '#src/generated/protocol';
  import TrashIcon from 'phosphor-svelte/lib/TrashIcon';

  import { useCoreClient } from '#lib/core/context.js';
  import { i18n } from '#lib/i18n.js';
  import type { MatrixLink } from '#lib/rooms/matrix-link.js';
  import { messageArchive } from '#lib/settings/message-archive.svelte.js';
  import { preferences } from '#lib/settings/preferences.svelte.js';
  import { formatTime } from '#lib/ui/date-time.js';

  import { memberName } from '../members/members.js';
  import FormattedBody from './FormattedBody.svelte';
  import MessageBody from './MessageBody.svelte';

  interface Props {
    item: TimelineItemView;
    roomId: string;
    archived?: ArchivedMessageView | null;
    redactionReason?: string | null;
    redactedBy?: string | null;
    senderTimezone: string | null;
    members: readonly MemberView[];
    canRedactOthers: boolean;
    encrypted: boolean | null;
    onMatrixLink?: (link: MatrixLink, anchor: HTMLAnchorElement) => void;
    onOpenMedia?: (eventId: string) => void;
    onSenderProfile?: (userId: string, anchor: HTMLElement) => void;
    onEditHistory?: () => void;
  }

  let {
    item,
    roomId,
    archived = $bindable(null),
    redactionReason = null,
    redactedBy = null,
    senderTimezone,
    members,
    canRedactOthers,
    encrypted,
    onMatrixLink,
    onOpenMedia,
    onSenderProfile,
    onEditHistory,
  }: Props = $props();
  const core = useCoreClient();

  $effect(() => {
    const eventId = item.event_id;
    void messageArchive.revision;
    if (!preferences.retainDeletedMessages || eventId === null || !roomId) {
      archived = null;
      return;
    }
    let current = true;
    archived = null;
    void core.rpc.timeline
      .archivedEvent({ room_id: roomId, event_id: eventId })
      .then((found) => {
        if (current) archived = found;
      })
      .catch((error: unknown) => {
        console.debug('[sable timeline] local archive unavailable', error);
      });
    return () => {
      current = false;
    };
  });

  const deletedBy = $derived(archived?.deleted_by ?? redactedBy);
  const deletedName = $derived(deletedBy ? memberName(members, deletedBy) : null);
  const deletedAt = $derived(archived?.deleted_at ?? null);
  const reason = $derived(
    (item.content.kind === 'redacted' ? item.content.reason : null) ?? redactionReason
  );
</script>

{#if archived}
  {@const content = archived.content}
  <section class="retained" aria-label={i18n.t('timeline.retainedDeleted')}>
    <div class="deleted-meta">
      <span class="deleted-badge">
        <TrashIcon size={13} aria-hidden="true" />
        {#if deletedName && deletedAt !== null}
          {i18n.t('timeline.retainedDeletedByAt', {
            name: deletedName,
            time: formatTime(deletedAt),
          })}
        {:else if deletedName}
          {i18n.t('timeline.retainedDeletedBy', { name: deletedName })}
        {:else if deletedAt !== null}
          {i18n.t('timeline.retainedDeletedAt', { time: formatTime(deletedAt) })}
        {:else}
          {i18n.t('timeline.retainedDeleted')}
        {/if}
      </span>
      {#if reason}<span class="deleted-reason">{reason}</span>{/if}
    </div>
    <div class="retained-content">
      {#if content.kind === 'message'}
        <div class={['retained-text', { 'has-edited': content.edited }]}>
          <FormattedBody html={content.html} {senderTimezone} {onMatrixLink} />
          {#if content.edited && onEditHistory}
            <button
              class="edited"
              type="button"
              aria-label={i18n.t('timeline.editHistory')}
              onclick={onEditHistory}
            >
              {i18n.t('timeline.edited')}
            </button>
          {:else if content.edited}
            <span class="edited">{i18n.t('timeline.edited')}</span>
          {/if}
        </div>
      {:else}
        <MessageBody
          item={{ ...item, content }}
          {senderTimezone}
          {members}
          {canRedactOthers}
          {encrypted}
          {onMatrixLink}
          {onOpenMedia}
          {onSenderProfile}
        />
      {/if}
    </div>
  </section>
{:else}
  <MessageBody
    {item}
    {canRedactOthers}
    {redactionReason}
    {redactedBy}
    {senderTimezone}
    {members}
    {encrypted}
    {onMatrixLink}
    {onOpenMedia}
    {onSenderProfile}
  />
{/if}

<style>
  .retained {
    border: var(--border-width) solid var(--crit-container);
    border-radius: var(--radii-300);
    display: grid;
    gap: var(--space-150);
    max-width: 100%;
    padding: var(--space-200);
  }

  .deleted-meta {
    align-items: center;
    display: flex;
    flex-wrap: wrap;
    font-size: var(--font-size-small);
    gap: var(--space-100) var(--space-200);
    line-height: var(--line-height-small);
  }

  .deleted-badge {
    align-items: center;
    background: var(--surface-var-container);
    border-radius: var(--radii-200);
    color: var(--surface-var-on-container);
    display: inline-flex;
    gap: var(--space-100);
    padding: var(--space-050) var(--space-150);
  }

  .deleted-reason {
    color: var(--surface-var-on-container);
    overflow-wrap: anywhere;
  }

  .retained-content {
    min-width: 0;
    opacity: var(--opacity-secondary);
  }

  .retained-text {
    min-width: 0;
  }

  .edited {
    color: var(--surface-var-on-container);
    font-size: var(--font-size-small);
    margin-inline-start: var(--space-100);
  }

  button.edited {
    cursor: pointer;
    text-decoration: underline;
    text-decoration-color: var(--surface-var-container-line);
    text-underline-offset: var(--space-050);
  }
</style>
