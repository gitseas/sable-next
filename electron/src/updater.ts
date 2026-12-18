import { ipcMain, type WebFrameMain } from 'electron';

type IsAppFrame = (frame: WebFrameMain | null | undefined) => boolean;
type WatchFlatpakUpdates = (notify: () => void) => void;

/** Spyble does not contact Sable's release feeds or self-update. */
export function supportsAutoUpdate(): boolean {
  return false;
}

/** Keep the existing IPC surface inert so older renderer code cannot trigger a feed request. */
export function registerUpdater(
  _isAppFrame: IsAppFrame,
  _watchFlatpak?: WatchFlatpakUpdates
): void {
  ipcMain.handle('sable-update-check', () => null);
  ipcMain.handle('sable-update-latest-version', () => null);
  ipcMain.handle('sable-update-download', () => undefined);
  ipcMain.handle('sable-update-install', () => undefined);
}
