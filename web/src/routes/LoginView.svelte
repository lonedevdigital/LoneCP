<script lang="ts">
  import { api } from '../lib/api/client';
  import { app } from '../lib/stores/app.svelte';
  import Icon from '../lib/components/Icon.svelte';

  let username = $state('admin');
  let password = $state('');
  let totpCode = $state('');
  let showPassword = $state(false);
  let requires2fa = $state(false);
  let loading = $state(false);
  let errorMsg = $state('');

  async function submitLogin(e: SubmitEvent) {
    e.preventDefault();
    errorMsg = '';
    loading = true;
    try {
      const res = await api<{ requires_2fa: boolean; username: string }>('/auth/login', {
        method: 'POST',
        body: JSON.stringify({
          username,
          password,
          totp_code: requires2fa ? totpCode : undefined,
        }),
      });
      if (res.requires_2fa) {
        requires2fa = true;
        return;
      }
      await app.checkAuth();
      app.notify(`Welcome back, ${res.username}`, 'success');
    } catch (err: any) {
      errorMsg = err?.message || 'Authentication failed';
    } finally {
      loading = false;
    }
  }
</script>

<div class="min-h-screen flex items-center justify-center p-4 bg-bg">
  <div class="w-full max-w-sm rounded border bg-surface-low p-6 space-y-5">
    <div class="flex items-center justify-between">
      <div class="flex items-center gap-2.5">
        <div class="w-8 h-8 rounded-sm bg-primary-container text-white flex items-center justify-center">
          <Icon name="server" size={18} />
        </div>
        <div>
          <h1 class="text-lg font-semibold tracking-tight leading-none">loneCP</h1>
          <p class="text-xs text-fg-muted mt-0.5">Native Server Control Panel</p>
        </div>
      </div>
      <span class="inline-flex items-center gap-1 px-2 py-0.5 rounded-full text-[11px] font-medium bg-success-container text-success-fg">
        <Icon name="lock" size={12} />
        TLS
      </span>
    </div>

    {#if errorMsg}
      <div class="p-2.5 rounded-sm bg-danger-container text-danger-fg text-xs font-medium">
        {errorMsg}
      </div>
    {/if}

    <form onsubmit={submitLogin} class="space-y-4">
      {#if !requires2fa}
        <div class="space-y-1.5">
          <label for="login-user" class="block text-xs font-medium text-fg-muted">Username</label>
          <input
            id="login-user"
            type="text"
            bind:value={username}
            required
            autocomplete="username"
            class="w-full h-9 px-3 rounded-sm border bg-surface-lowest text-sm focus:outline-none focus:border-primary"
          />
        </div>

        <div class="space-y-1.5">
          <label for="login-pass" class="block text-xs font-medium text-fg-muted">Password</label>
          <div class="relative">
            <input
              id="login-pass"
              type={showPassword ? 'text' : 'password'}
              bind:value={password}
              required
              autocomplete="current-password"
              class="w-full h-9 px-3 pr-9 rounded-sm border bg-surface-lowest text-sm focus:outline-none focus:border-primary"
            />
            <button
              type="button"
              onclick={() => (showPassword = !showPassword)}
              class="absolute right-2 top-2 text-fg-muted hover:text-fg"
              aria-label="Toggle password visibility"
            >
              <Icon name="eye" size={16} />
            </button>
          </div>
        </div>
      {:else}
        <div class="p-3 rounded-sm bg-surface text-xs text-fg-muted">
          Enter the 6-digit verification code from your authenticator app for <strong class="text-fg">{username}</strong>.
        </div>
        <div class="space-y-1.5">
          <label for="login-totp" class="block text-xs font-medium text-fg-muted">2FA Code</label>
          <input
            id="login-totp"
            type="text"
            inputmode="numeric"
            maxlength="6"
            bind:value={totpCode}
            required
            placeholder="000000"
            class="w-full h-10 px-3 rounded-sm border bg-surface-lowest font-mono text-center text-base tracking-[0.35em] focus:outline-none focus:border-primary"
          />
        </div>
      {/if}

      <button
        type="submit"
        disabled={loading}
        class="w-full h-9 rounded-sm bg-primary-container hover:opacity-90 text-white text-sm font-medium transition-opacity disabled:opacity-50"
      >
        {loading ? 'Authenticating...' : requires2fa ? 'Verify 2FA & Sign In' : 'Sign In'}
      </button>

      {#if requires2fa}
        <button
          type="button"
          onclick={() => { requires2fa = false; totpCode = ''; }}
          class="w-full text-xs text-fg-muted hover:text-fg"
        >
          Back to password login
        </button>
      {/if}
    </form>
  </div>
</div>
