// @vitest-environment happy-dom

import { afterEach, beforeEach, expect, test, vi } from 'vitest';

const mocks = vi.hoisted(() => ({
  isTauri: vi.fn(),
  osType: vi.fn(),
}));

vi.mock('@tauri-apps/api/core', () => ({ isTauri: mocks.isTauri }));
vi.mock('@tauri-apps/plugin-os', () => ({ type: mocks.osType }));

beforeEach(() => {
  mocks.isTauri.mockReturnValue(true);
  mocks.osType.mockReturnValue('android');
  vi.stubEnv('VITE_APP_VERSION', '1.2.3');
});

afterEach(() => {
  vi.unstubAllEnvs();
  vi.unstubAllGlobals();
  vi.resetModules();
});

async function load() {
  return import('./updates');
}

test('mobile never requests the upstream release manifest', async () => {
  const fetch = vi.fn();
  vi.stubGlobal('fetch', fetch);

  const { checkForMobileUpdate, updatePlatform } = await load();

  expect(updatePlatform()).toBe('mobile');
  await expect(checkForMobileUpdate()).resolves.toBe(false);
  expect(fetch).not.toHaveBeenCalled();
});

test.each([
  ['1.2.3', '1.2.4', true],
  ['1.2.3', '1.2.3', false],
  ['1.2.3-nightly.261102101830.g1f8e484fbccb', '1.2.3-nightly.261102225045.g31a82d40d5f4', true],
  ['1.2.3', null, false],
])('a packaged desktop build on %s compares against %s', async (current, latest, newer) => {
  vi.stubEnv('VITE_APP_VERSION', current);
  vi.stubGlobal('sableElectron', { latestVersion: () => Promise.resolve(latest) });

  const { checkForPackagedUpdate } = await load();

  await expect(checkForPackagedUpdate()).resolves.toBe(newer ? latest : null);
});

test.each(['linux', 'darwin', 'win32'])(
  'desktop update checks are disabled on %s',
  async (platform) => {
    vi.stubGlobal('sableElectron', { platform });
    vi.stubGlobal('__SABLE_AUTO_UPDATE__', true);

    const { supportsAutoUpdate, supportsDesktopUpdateChecks } = await load();

    expect(supportsAutoUpdate()).toBe(false);
    expect(supportsDesktopUpdateChecks()).toBe(false);
  }
);
