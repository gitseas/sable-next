<script lang="ts">
  import { useCoreClient } from '#lib/core/context.js';
  import { i18n } from '#lib/i18n.js';
  import { invalidateMessageArchive } from '#lib/settings/message-archive.svelte.js';
  import Button from '#lib/ui/primitives/Button.svelte';
  import ConfirmDialog from '#lib/ui/primitives/ConfirmDialog.svelte';
  import SettingsRow from '#lib/ui/primitives/SettingsRow.svelte';
  import { toasts } from '#lib/ui/toasts.svelte.js';
  import '#lib/ui/primitives/settings-row.css';

  const core = useCoreClient();
  let confirming = $state(false);
  let clearing = $state(false);
  let failed = $state<string | null>(null);

  async function clearArchive(): Promise<void> {
    if (clearing) return;
    clearing = true;
    failed = null;
    try {
      await core.rpc.session.clearMessageArchive();
      invalidateMessageArchive();
      confirming = false;
      toasts.info(i18n.t('settings.messageArchiveCleared'));
    } catch (error) {
      console.warn('[sable settings] message archive purge failed', error);
      failed = i18n.t('errors.actionFailed');
    } finally {
      clearing = false;
    }
  }
</script>

<p class="settings-description">{i18n.t('settings.messageArchiveBackgroundHint')}</p>

<ul class="settings-rows">
  <SettingsRow
    id="clear-message-archive"
    title={i18n.t('settings.clearMessageArchive')}
    description={i18n.t('settings.clearMessageArchiveHint')}
  >
    <Button
      size="small"
      variant="danger"
      loading={clearing}
      onclick={() => {
        confirming = true;
      }}
    >
      {i18n.t('settings.clearMessageArchiveAction')}
    </Button>
  </SettingsRow>
</ul>

<ConfirmDialog
  bind:open={confirming}
  title={i18n.t('settings.clearMessageArchiveConfirmTitle')}
  description={i18n.t('settings.clearMessageArchiveConfirmDescription')}
  confirmLabel={i18n.t('settings.clearMessageArchiveAction')}
  busy={clearing}
  error={failed}
  onConfirm={() => void clearArchive()}
/>
