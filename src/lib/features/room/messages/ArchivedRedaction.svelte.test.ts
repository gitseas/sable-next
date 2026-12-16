// @vitest-environment happy-dom

import { render, screen } from '@testing-library/svelte';
import { userEvent } from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';

import type { TimelineItemView } from '#src/generated/protocol';

vi.mock('#lib/core/context.js');
vi.mock('#lib/rooms/room-list.svelte.js', () => ({
  useRoomList: () => ({ rooms: [] }),
}));

import { core } from '#lib/core/__mocks__/context.js';
import { invalidateMessageArchive, messageArchive } from '#lib/settings/message-archive.svelte.js';
import { applyPreferences, preferences, setPreference } from '#lib/settings/preferences.svelte.js';
import { withRowFields } from '../timeline/row-fixtures.js';
import ArchivedRedaction from './ArchivedRedaction.svelte';

const initial = { ...preferences };

function item(): TimelineItemView {
  return withRowFields({
    id: 'deleted',
    event_id: '$deleted',
    transaction_id: null,
    send_state: null,
    sender: '@alice:example.org',
    sender_name: 'Alice',
    sender_avatar: null,
    timestamp: 0,
    content: {
      kind: 'redacted',
      reason: null,
      redacted_by: '@mod:example.org',
      redaction_id: '$redaction',
      pruned: false,
    },
    in_reply_to: null,
    thread_root: null,
    thread_summary: null,
    reactions: [],
    is_own: false,
    read_by: [],
    read_timestamps: {},
    per_message_profile: null,
    bundled_link_previews: [],
    link_previews_removed: null,
    shared_by: null,
    redacted_on_ban: null,
    mention: 'none',
    forwarded: null,
    forum_title: null,
    shield: null,
  });
}

function props(onEditHistory?: () => void) {
  return {
    item: item(),
    roomId: '!room:example.org',
    redactionReason: null,
    redactedBy: '@mod:example.org',
    senderTimezone: null,
    members: [],
    canRedactOthers: false,
    encrypted: false,
    onEditHistory,
  };
}

afterEach(() => {
  applyPreferences(initial);
  messageArchive.revision = 0;
  core.rpc.timeline.archivedEvent.mockReset();
});

test('renders retained sanitized content with deletion metadata and revision access', async () => {
  const user = userEvent.setup();
  const onEditHistory = vi.fn();
  setPreference('retainDeletedMessages', true);
  core.rpc.timeline.archivedEvent.mockResolvedValue({
    content: {
      kind: 'message',
      body: 'second revision',
      html: '<p>second revision</p>',
      msgtype: 'text',
      edited: true,
      jumbo: null,
    },
    deleted_by: '@mod:example.org',
    deleted_at: 1_700_000_000_000,
  });
  render(ArchivedRedaction, { props: props(onEditHistory) });

  expect(await screen.findByText('second revision')).toBeInTheDocument();
  expect(screen.getByText(/Deleted by @mod:example.org/)).toBeInTheDocument();
  expect(screen.queryByText('Message deleted')).not.toBeInTheDocument();
  expect(core.rpc.timeline.archivedEvent).toHaveBeenCalledWith({
    room_id: '!room:example.org',
    event_id: '$deleted',
  });

  await user.click(screen.getByRole('button', { name: 'Version history' }));
  expect(onEditHistory).toHaveBeenCalledOnce();
});

test('an explicit purge drops an open retained view back to the tombstone', async () => {
  setPreference('retainDeletedMessages', true);
  core.rpc.timeline.archivedEvent.mockResolvedValue({
    content: {
      kind: 'message',
      body: 'retained',
      html: 'retained',
      msgtype: 'text',
      edited: false,
      jumbo: null,
    },
    deleted_by: null,
    deleted_at: null,
  });
  render(ArchivedRedaction, { props: props() });
  expect(await screen.findByText('retained')).toBeInTheDocument();

  core.rpc.timeline.archivedEvent.mockResolvedValue(null);
  invalidateMessageArchive();

  expect(await screen.findByText('Message deleted by @mod:example.org')).toBeInTheDocument();
  expect(screen.queryByText('retained')).not.toBeInTheDocument();
});

test('disabled retention keeps the normal tombstone and does not query the archive', () => {
  setPreference('retainDeletedMessages', false);
  render(ArchivedRedaction, { props: props() });

  expect(screen.getByText('Message deleted by @mod:example.org')).toBeInTheDocument();
  expect(core.rpc.timeline.archivedEvent).not.toHaveBeenCalled();
});
