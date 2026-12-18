import { beforeEach, expect, test, vi } from 'vitest';

const mocks = vi.hoisted(() => ({
  handle: vi.fn<(channel: string, handler: (event: object) => unknown) => void>(),
}));

vi.mock('electron', () => ({ ipcMain: { handle: mocks.handle } }));

import { registerUpdater, supportsAutoUpdate } from './updater';

beforeEach(() => {
  vi.clearAllMocks();
});

test('self-update and release-feed checks are disabled', async () => {
  const fetch = vi.fn();
  vi.stubGlobal('fetch', fetch);
  const watchFlatpak = vi.fn();

  expect(supportsAutoUpdate()).toBe(false);
  registerUpdater(() => true, watchFlatpak);

  const handlers = new Map(mocks.handle.mock.calls.map(([channel, handler]) => [channel, handler]));
  expect(handlers.size).toBe(4);
  expect(await handlers.get('sable-update-check')?.({})).toBeNull();
  expect(await handlers.get('sable-update-latest-version')?.({})).toBeNull();
  expect(handlers.get('sable-update-download')?.({})).toBeUndefined();
  expect(handlers.get('sable-update-install')?.({})).toBeUndefined();
  expect(fetch).not.toHaveBeenCalled();
  expect(watchFlatpak).not.toHaveBeenCalled();

  vi.unstubAllGlobals();
});
