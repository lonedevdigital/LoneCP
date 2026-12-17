<script lang="ts">
  import { onMount } from 'svelte';
  import { api } from '../lib/api/client';
  import { app } from '../lib/stores/app.svelte';

  let settings = $state<Record<string, string>>({});
  let panelDomain = $state('');
  let sslEmail = $state('');
  let restrictIp = $state(false);

  let curPw = $state('');
  let newPw = $state('');

  let totpQrSvg = $state('');
  let totpSecret = $state('');
  let totpCode = $state('');

  let exportedBundle = $state('');
  let importBundle = $state('');

  async function loadSettings() {
    settings = await api<Record<string, string>>('/settings');
    panelDomain = settings.panel_domain || '';
    restrictIp = settings.restrict_ip_access === 'true';
  }

  async function bindDomain(e: SubmitEvent) {
    e.preventDefault();
    try {
      const res = await api<{ message: string }>('/settings/bind-domain', {
        method: 'POST',
        body: JSON.stringify({
          domain: panelDomain,
          email: sslEmail || undefined,
          restrict_ip_access: restrictIp,
        }),
      });
      app.notify(res.message, 'success');
      await loadSettings();
      await app.checkAuth();
    } catch (err: any) {
      app.notify(err?.message || 'Domain bind failed', 'error');
    }
  }

  async function unbindDomain() {
    const res = await api<{ message: string }>('/settings/unbind-domain', { method: 'POST' });
    app.notify(res.message, 'info');
    await loadSettings();
    await app.checkAuth();
  }

  async function saveGeneral(e: SubmitEvent) {
    e.preventDefault();
    await api('/settings', {
      method: 'PUT',
      body: JSON.stringify({
        panel_port: settings.panel_port || '8443',
        release_retention_count: settings.release_retention_count || '5',
        swap_alert_mb: settings.swap_alert_mb || '512',
      }),
    });
    app.notify('Settings saved (port change applies after loneCP service restart)', 'success');
  }

  async function changePassword(e: SubmitEvent) {
    e.preventDefault();
    try {
      const res = await api<{ message: string }>('/auth/change-password', {
        method: 'POST',
        body: JSON.stringify({ current_password: curPw, new_password: newPw }),
      });
      app.notify(res.message, 'success');
      await app.logout();
    } catch (err: any) {
      app.notify(err?.message || 'Failed to change password', 'error');
    }
  }

  async function setup2fa() {
    const res = await api<{ secret: string; qr_svg: string }>('/auth/totp/setup', { method: 'POST' });
    totpSecret = res.secret;
    totpQrSvg = res.qr_svg;
  }

  async function enable2fa(e: SubmitEvent) {
    e.preventDefault();
    try {
      await api('/auth/totp/enable', { method: 'POST', body: JSON.stringify({ code: totpCode }) });
      app.notify('2FA enabled', 'success');
      totpQrSvg = '';
      await app.checkAuth();
    } catch (err: any) {
      app.notify(err?.message || 'Invalid 2FA code', 'error');
    }
  }

  async function disable2fa() {
    await api('/auth/totp/disable', { method: 'POST' });
    app.notify('2FA disabled', 'info');
    await app.checkAuth();
  }

  async function revokeAll() {
    await api('/auth/revoke-all', { method: 'POST' });
    app.notify('All active sessions revoked', 'info');
    await app.logout();
  }

  async function exportConfig() {
    const res = await api<{ encrypted_bundle: string }>('/settings/export');
    exportedBundle = res.encrypted_bundle;
  }

  async function importConfig() {
    try {
      const res = await api<{ restored_settings: number }>('/settings/import', {
        method: 'POST',
        body: JSON.stringify({ encrypted_bundle: importBundle }),
      });
      app.notify(`Restored ${res.restored_settings} settings`, 'success');
      await loadSettings();
    } catch (err: any) {
      app.notify(err?.message || 'Invalid backup bundle', 'error');
    }
  }

  onMount(loadSettings);
</script>

<div class="space-y-6">
  <div>
    <h2 class="text-xl font-semibold tracking-tight">Panel Settings &amp; Security</h2>
    <p class="text-xs text-fg-muted mt-0.5">Configure IP-first vs Domain access, 2FA TOTP, retention policies, and encrypted panel backup</p>
  </div>

  <div class="grid grid-cols-1 lg:grid-cols-2 gap-4">
    <!-- Access Mode & Domain Binding -->
    <form onsubmit={bindDomain} class="rounded border bg-surface-lowest p-4 space-y-3">
      <div class="flex items-center justify-between">
        <h3 class="text-sm font-semibold">Panel Access &amp; Domain Binding</h3>
        <span class="px-2 py-0.5 rounded-full text-[11px] font-mono bg-surface-high">
          Mode: {settings.access_mode === 'domain' ? 'Domain' : 'IP-First HTTPS'}
        </span>
      </div>
      <p class="text-xs text-fg-muted">
        Starts in IP Mode (<code>https://&lt;IP&gt;:{settings.panel_port || '8443'}</code>). Bind a subdomain later with automatic Nginx reverse proxy + Let's Encrypt SSL.
      </p>
      <div>
        <label class="block text-xs text-fg-muted mb-1">Panel Subdomain</label>
        <input bind:value={panelDomain} required placeholder="cp.yourdomain.com" class="w-full h-9 px-3 rounded-sm border bg-surface-low font-mono text-sm" />
      </div>
      <div>
        <label class="block text-xs text-fg-muted mb-1">Let's Encrypt Email (optional for auto SSL)</label>
        <input type="email" bind:value={sslEmail} placeholder="admin@yourdomain.com" class="w-full h-9 px-3 rounded-sm border bg-surface-low text-sm" />
      </div>
      <label class="flex items-center gap-2 text-xs cursor-pointer">
        <input type="checkbox" bind:checked={restrictIp} />
        Restrict IP Access (bind loneCP to 127.0.0.1 &amp; close public panel port in UFW)
      </label>
      <div class="flex items-center gap-2 pt-1">
        <button type="submit" class="px-4 h-9 rounded-sm bg-primary-container text-white text-xs font-medium">Bind Domain + SSL</button>
        {#if settings.access_mode === 'domain'}
          <button type="button" onclick={unbindDomain} class="px-3 h-9 rounded-sm border text-xs">Revert to IP Mode</button>
        {/if}
      </div>
    </form>

    <!-- General & Retention -->
    <form onsubmit={saveGeneral} class="rounded border bg-surface-lowest p-4 space-y-3">
      <h3 class="text-sm font-semibold">Port &amp; Retention Policies</h3>
      <div class="grid grid-cols-3 gap-3">
        <div>
          <label class="block text-xs text-fg-muted mb-1">Panel Port</label>
          <input bind:value={settings.panel_port} class="w-full h-9 px-3 rounded-sm border bg-surface-low font-mono text-sm" />
        </div>
        <div>
          <label class="block text-xs text-fg-muted mb-1">Keep Releases</label>
          <input bind:value={settings.release_retention_count} class="w-full h-9 px-3 rounded-sm border bg-surface-low font-mono text-sm" />
        </div>
        <div>
          <label class="block text-xs text-fg-muted mb-1">Swap Alert (MB)</label>
          <input bind:value={settings.swap_alert_mb} class="w-full h-9 px-3 rounded-sm border bg-surface-low font-mono text-sm" />
        </div>
      </div>
      <button type="submit" class="px-4 h-9 rounded-sm bg-primary-container text-white text-xs font-medium">Save Preferences</button>

      <div class="pt-3 border-t space-y-2">
        <h4 class="text-xs font-semibold">Account Password &amp; Sessions</h4>
        <div class="grid grid-cols-2 gap-2">
          <input type="password" bind:value={curPw} placeholder="Current password" class="h-9 px-2.5 rounded-sm border bg-surface-low text-xs" />
          <input type="password" bind:value={newPw} placeholder="New password (min 8)" class="h-9 px-2.5 rounded-sm border bg-surface-low text-xs" />
        </div>
        <div class="flex flex-wrap gap-2">
          <button type="button" onclick={(e) => changePassword(e as any)} class="px-3 h-8 rounded-sm border bg-surface-low text-xs font-medium">Change Password</button>
          <button type="button" onclick={revokeAll} class="px-3 h-8 rounded-sm border text-danger-fg text-xs font-medium">Revoke All Sessions</button>
        </div>
      </div>
    </form>

    <!-- 2FA TOTP -->
    <div class="rounded border bg-surface-lowest p-4 space-y-3">
      <div class="flex items-center justify-between">
        <h3 class="text-sm font-semibold">Two-Factor Authentication (TOTP)</h3>
        <span class="px-2 py-0.5 rounded-full text-[11px] {app.user?.totp_enabled ? 'bg-success-container text-success-fg' : 'bg-surface-high text-fg-muted'}">
          {app.user?.totp_enabled ? 'Enabled' : 'Disabled'}
        </span>
      </div>
      {#if !app.user?.totp_enabled}
        <button type="button" onclick={setup2fa} class="px-3 h-8 rounded-sm bg-primary-container text-white text-xs font-medium">Generate 2FA QR Code</button>
        {#if totpQrSvg}
          <div class="p-3 rounded-sm border bg-white inline-block">{@html totpQrSvg}</div>
          <p class="text-xs font-mono text-fg-muted">Secret: {totpSecret}</p>
          <form onsubmit={enable2fa} class="flex items-center gap-2">
            <input bind:value={totpCode} required maxlength="6" placeholder="6-digit code" class="h-9 px-3 rounded-sm border bg-surface-low font-mono text-sm w-40" />
            <button type="submit" class="px-4 h-9 rounded-sm bg-primary-container text-white text-xs font-medium">Verify &amp; Enable</button>
          </form>
        {/if}
      {:else}
        <button type="button" onclick={disable2fa} class="px-3 h-8 rounded-sm border text-danger-fg text-xs font-medium">Disable 2FA</button>
      {/if}
    </div>

    <!-- Encrypted Config Backup -->
    <div class="rounded border bg-surface-lowest p-4 space-y-3">
      <h3 class="text-sm font-semibold">Encrypted Panel Config Backup</h3>
      <div class="flex gap-2">
        <button type="button" onclick={exportConfig} class="px-3 h-8 rounded-sm border bg-surface-low text-xs font-medium">Export Encrypted Bundle</button>
      </div>
      {#if exportedBundle}
        <textarea readonly value={exportedBundle} rows="3" class="w-full p-2 rounded-sm border bg-surface-low font-mono text-[11px]"></textarea>
      {/if}
      <textarea bind:value={importBundle} rows="2" placeholder="Paste encrypted bundle to restore..." class="w-full p-2 rounded-sm border bg-surface-low font-mono text-[11px]"></textarea>
      <button type="button" onclick={importConfig} class="px-3 h-8 rounded-sm bg-primary-container text-white text-xs font-medium">Restore Config</button>
    </div>
  </div>
</div>
