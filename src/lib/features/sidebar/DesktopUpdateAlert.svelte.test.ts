// @vitest-environment happy-dom

import { render } from '@testing-library/svelte';
import { tick } from 'svelte';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';

import { preferences } from '#lib/settings/preferences.svelte.js';
import Harness from './DesktopUpdateAlertHarness.test.svelte';

const latestVersion = vi.fn<() => Promise<string | null>>();

beforeEach(() => {
  preferences.autoUpdateCheck = true;
  vi.stubEnv('VITE_APP_VERSION', '1.2.3');
  vi.stubGlobal('__SABLE_AUTO_UPDATE__', false);
  vi.stubGlobal('sableElectron', { platform: 'linux', latestVersion });
  latestVersion.mockResolvedValue('1.3.0');
});

afterEach(() => {
  preferences.autoUpdateCheck = true;
  vi.unstubAllGlobals();
  vi.unstubAllEnvs();
  vi.restoreAllMocks();
});

test('desktop builds never poll the upstream package feed', async () => {
  render(Harness);
  await tick();

  expect(latestVersion).not.toHaveBeenCalled();
});
