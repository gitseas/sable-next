// @vitest-environment happy-dom

import { render, screen, within } from '@testing-library/svelte';
import { userEvent } from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';

vi.mock('#lib/core/context.js');

import { core } from '#lib/core/__mocks__/context.js';
import { messageArchive } from '#lib/settings/message-archive.svelte.js';
import MessageArchiveSettings from './MessageArchiveSettings.svelte';

afterEach(() => {
  messageArchive.revision = 0;
  core.rpc.session.clearMessageArchive.mockReset();
});

test('purges the account archive only after confirmation', async () => {
  const user = userEvent.setup();
  core.rpc.session.clearMessageArchive.mockResolvedValue(null);
  render(MessageArchiveSettings);

  await user.click(screen.getByRole('button', { name: 'Clear archive' }));
  expect(core.rpc.session.clearMessageArchive).not.toHaveBeenCalled();

  const dialog = await screen.findByRole('dialog');
  await user.click(within(dialog).getByRole('button', { name: 'Clear archive' }));

  await vi.waitFor(() => {
    expect(core.rpc.session.clearMessageArchive).toHaveBeenCalledOnce();
    expect(messageArchive.revision).toBe(1);
  });
});

test('keeps the confirmation open when the purge fails', async () => {
  const user = userEvent.setup();
  core.rpc.session.clearMessageArchive.mockRejectedValue(new Error('database busy'));
  render(MessageArchiveSettings);

  await user.click(screen.getByRole('button', { name: 'Clear archive' }));
  const dialog = await screen.findByRole('dialog');
  await user.click(within(dialog).getByRole('button', { name: 'Clear archive' }));

  expect(await within(dialog).findByRole('alert')).toBeInTheDocument();
  expect(screen.getByRole('dialog')).toBeInTheDocument();
  expect(messageArchive.revision).toBe(0);
});
