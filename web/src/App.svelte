<script lang="ts">
  import { onMount } from 'svelte';
  import { formatBytes } from './lib/api/client';
  import { app, type RouteId } from './lib/stores/app.svelte';
  import Icon from './lib/components/Icon.svelte';

  import LoginView from './routes/LoginView.svelte';
  import DashboardView from './routes/DashboardView.svelte';
  import GithubAppsView from './routes/GithubAppsView.svelte';
  import Pm2View from './routes/Pm2View.svelte';
  import DomainsView from './routes/DomainsView.svelte';
  import DatabasesView from './routes/DatabasesView.svelte';
  import FilesView from './routes/FilesView.svelte';
  import InstallerView from './routes/InstallerView.svelte';
  import FirewallView from './routes/FirewallView.svelte';
  import LogsView from './routes/LogsView.svelte';
  import SettingsView from './routes/SettingsView.svelte';

  const navItems: { id: RouteId; label: string; icon: string }[] = [
    { id: 'dashboard', label: 'Dashboard', icon: 'dashboard' },
    { id: 'github', label: 'GitHub Apps', icon: 'github' },
    { id: 'pm2', label: 'PM2 Manager', icon: 'cpu' },
    { id: 'domains', label: 'Domains & SSL', icon: 'globe' },
    { id: 'databases', label: 'Databases', icon: 'database' },
    { id: 'files', label: 'File Manager', icon: 'folder' },
    { id: 'installer', label: 'Software Store', icon: 'package' },
    { id: 'firewall', label: 'Firewall & Cron', icon: 'shield' },
    { id: 'terminal', label: 'Web Terminal', icon: 'terminal' },
    { id: 'logs', label: 'Centralized Logs', icon: 'logs' },
    { id: 'settings', label: 'Panel Settings', icon: 'settings' },
  ];

  onMount(() => {
    app.initTheme();
    app.checkAuth();
  });

  let activeLabel = $derived(navItems.find((i) => i.id === app.route)?.label || 'Dashboard');
</script>

{#if !app.authChecked}
  <div class="min-h-screen flex items-center justify-center bg-bg text-fg-muted text-xs font-mono">
    Initializing loneCP...
  </div>
{:else if !app.user}
  <LoginView />
{:else}
  <div class="min-h-screen flex bg-bg text-fg">
    <!-- Mobile Drawer Backdrop -->
    {#if app.sidebarOpen}
      <button
        type="button"
        aria-label="Close navigation"
        onclick={() => (app.sidebarOpen = false)}
        class="fixed inset-0 z-30 bg-black/60 lg:hidden"
      ></button>
    {/if}

    <!-- Fixed Left Sidebar (240px) -->
    <aside
      class="fixed lg:sticky top-0 left-0 z-40 h-screen w-60 shrink-0 flex flex-col justify-between border-r bg-surface-lowest transition-transform duration-150 lg:translate-x-0 {app.sidebarOpen ? 'translate-x-0' : '-translate-x-full'}"
    >
      <div class="flex flex-col min-h-0 flex-1">
        <div class="h-14 px-4 flex items-center justify-between border-b shrink-0">
          <div class="flex items-center gap-2">
            <div class="w-7 h-7 rounded-sm bg-primary-container text-white flex items-center justify-center">
              <Icon name="server" size={16} />
            </div>
            <span class="font-semibold text-base tracking-tight">loneCP</span>
          </div>
          <span class="px-1.5 py-0.5 rounded-xs bg-surface-high font-mono text-[11px] text-fg-muted">
            v{app.user.version}
          </span>
        </div>

        <nav aria-label="Main Navigation" class="p-2 flex flex-col gap-0.5 overflow-y-auto flex-1">
          {#each navItems as item}
            <button
              type="button"
              onclick={() => app.navigate(item.id)}
              class="w-full flex items-center justify-between px-2.5 py-2 rounded-sm text-xs font-medium transition-colors duration-100 {app.route === item.id
                ? 'bg-primary-container text-white'
                : 'text-fg-muted hover:bg-surface-high hover:text-fg'}"
            >
              <span class="flex items-center gap-2.5">
                <Icon name={item.icon} size={17} />
                <span>{item.label}</span>
              </span>
              {#if item.id === 'github' && app.githubAppsCount > 0}
                <span class="px-1.5 py-0.5 rounded-full text-[10px] font-mono tabular-nums {app.route === 'github' ? 'bg-white/20 text-white' : 'bg-surface-high text-fg'}">
                  {app.githubAppsCount}
                </span>
              {/if}
            </button>
          {/each}
        </nav>
      </div>

      <!-- Panel Endpoint Status Footer -->
      <div class="p-3 border-t bg-surface-low shrink-0">
        <div class="flex items-center justify-between mb-1">
          <span class="text-[11px] font-medium text-fg-muted">Panel Endpoint</span>
          <span class="inline-flex items-center gap-1 px-1.5 py-0.5 rounded-full bg-success-container text-success-fg text-[10px] font-medium">
            <span class="w-1.5 h-1.5 rounded-full bg-success"></span>
            HTTPS
          </span>
        </div>
        <p class="font-mono text-[11px] truncate">
          {app.user.access_mode === 'domain' && app.user.panel_domain
            ? app.user.panel_domain
            : `${app.metrics?.local_ip || '0.0.0.0'}:${app.user.panel_port}`}
        </p>
        <p class="font-mono text-[11px] text-fg-muted">
          {app.user.platform_label || 'Ubuntu/Debian Native'}
        </p>
      </div>
    </aside>

    <!-- Main Workspace -->
    <div class="flex-1 min-w-0 flex flex-col">
      <!-- Sticky Top Header Bar (56px) -->
      <header class="sticky top-0 z-20 h-14 px-4 lg:px-6 border-b bg-surface-low flex items-center justify-between gap-3">
        <div class="flex items-center gap-2 min-w-0">
          <button
            type="button"
            onclick={() => (app.sidebarOpen = !app.sidebarOpen)}
            class="lg:hidden inline-flex items-center justify-center w-9 h-9 rounded-sm border bg-surface-lowest"
            aria-label="Open menu"
          >
            <Icon name="menu" size={18} />
          </button>
          <span class="text-xs text-fg-muted hidden sm:inline">loneCP</span>
          <Icon name="chevronRight" size={14} class="text-fg-muted hidden sm:inline" />
          <h1 class="text-sm font-semibold truncate">{activeLabel}</h1>
        </div>

        <div class="flex items-center gap-2.5">
          {#if app.metrics}
            <div class="hidden md:flex items-center gap-3 px-2.5 py-1 rounded-sm border bg-surface text-[11px] font-mono tabular-nums">
              <span class="flex items-center gap-1.5">
                <span class="w-1.5 h-1.5 rounded-full bg-success"></span>
                CPU <strong>{app.metrics.cpu_percent.toFixed(1)}%</strong>
              </span>
              <span class="w-px h-3.5 bg-border"></span>
              <span>
                RAM <strong>{formatBytes(app.metrics.ram_used_bytes)}/{formatBytes(app.metrics.ram_total_bytes)}</strong>
              </span>
            </div>
          {/if}

          <button
            type="button"
            onclick={() => app.toggleTheme()}
            aria-label="Toggle theme"
            class="inline-flex items-center justify-center w-9 h-9 rounded-sm border bg-surface-lowest hover:bg-surface-high"
          >
            <Icon name={app.dark ? 'sun' : 'moon'} size={17} />
          </button>

          <div class="flex items-center gap-2 pl-2 border-l">
            <span class="hidden sm:inline text-xs font-mono text-fg-muted">
              {app.user.username}@{app.metrics?.hostname || 'server'}
            </span>
            <button
              type="button"
              onclick={() => app.logout()}
              class="inline-flex items-center gap-1.5 px-2.5 h-9 rounded-sm border bg-surface-lowest hover:bg-surface-high text-xs font-medium"
            >
              <Icon name="logout" size={15} />
              <span class="hidden sm:inline">Logout</span>
            </button>
          </div>
        </div>
      </header>

      <main class="flex-1 p-4 lg:p-6 max-w-[1440px] w-full mx-auto">
        {#if app.route === 'dashboard'}
          <DashboardView />
        {:else if app.route === 'github'}
          <GithubAppsView />
        {:else if app.route === 'pm2'}
          <Pm2View />
        {:else if app.route === 'domains'}
          <DomainsView />
        {:else if app.route === 'databases'}
          <DatabasesView />
        {:else if app.route === 'files'}
          <FilesView />
        {:else if app.route === 'installer'}
          <InstallerView />
        {:else if app.route === 'firewall'}
          <FirewallView />
        {:else if app.route === 'terminal'}
          {#await import('./routes/TerminalView.svelte')}
            <div class="text-xs font-mono text-fg-muted p-4">Loading terminal...</div>
          {:then mod}
            {@const TerminalComponent = mod.default}
            <TerminalComponent />
          {/await}
        {:else if app.route === 'logs'}
          <LogsView />
        {:else if app.route === 'settings'}
          <SettingsView />
        {/if}
      </main>
    </div>
  </div>
{/if}

<!-- Toast Notifications -->
<div class="fixed bottom-4 right-4 z-50 flex flex-col gap-2 max-w-sm">
  {#each app.toasts as t (t.id)}
    <div
      class="px-3.5 py-2.5 rounded-sm border text-xs font-medium shadow-sm {t.type === 'error'
        ? 'bg-danger-container text-danger-fg border-danger'
        : t.type === 'success'
          ? 'bg-success-container text-success-fg border-success'
          : 'bg-surface-high text-fg'}"
    >
      {t.text}
    </div>
  {/each}
</div>
