import { api, createAuthenticatedWs } from '../api/client';

export type RouteId =
  | 'dashboard'
  | 'github'
  | 'pm2'
  | 'domains'
  | 'databases'
  | 'files'
  | 'installer'
  | 'firewall'
  | 'terminal'
  | 'logs'
  | 'settings';

export interface MeInfo {
  username: string;
  totp_enabled: boolean;
  version: string;
  is_linux_prod: boolean;
  platform_label: string;
  access_mode: string;
  panel_domain: string;
  panel_port: string;
}

export interface SystemMetrics {
  timestamp: string;
  cpu_percent: number;
  cpu_cores: number;
  load_avg: [number, number, number];
  ram_used_bytes: number;
  ram_total_bytes: number;
  ram_percent: number;
  swap_used_bytes: number;
  swap_total_bytes: number;
  disk_used_bytes: number;
  disk_total_bytes: number;
  disk_percent: number;
  disk_alert: boolean;
  net_rx_bytes_sec: number;
  net_tx_bytes_sec: number;
  uptime_secs: number;
  hostname: string;
  os_name: string;
  kernel: string;
  local_ip: string;
}

export interface ToastItem {
  id: number;
  type: 'success' | 'error' | 'info';
  text: string;
}

class AppStore {
  user = $state<MeInfo | null>(null);
  authChecked = $state(false);
  route = $state<RouteId>('dashboard');
  dark = $state(true);
  sidebarOpen = $state(false);
  toasts = $state<ToastItem[]>([]);

  metrics = $state<SystemMetrics | null>(null);
  cpuHistory = $state<number[]>([]);
  ramHistory = $state<number[]>([]);
  netRxHistory = $state<number[]>([]);
  netTxHistory = $state<number[]>([]);

  terminalInitialCwd = $state<string | null>(null);
  fileManagerTargetPath = $state<string | null>(null);
  githubAppsCount = $state<number>(0);

  private metricsWs: WebSocket | null = null;
  private toastSeq = 1;

  initTheme() {
    const saved = localStorage.getItem('lonecp_theme');
    this.dark = saved ? saved === 'dark' : true;
    document.documentElement.classList.toggle('dark', this.dark);
  }

  toggleTheme() {
    this.dark = !this.dark;
    localStorage.setItem('lonecp_theme', this.dark ? 'dark' : 'light');
    document.documentElement.classList.toggle('dark', this.dark);
  }

  notify(text: string, type: 'success' | 'error' | 'info' = 'info') {
    const id = this.toastSeq++;
    this.toasts = [...this.toasts.slice(-3), { id, type, text }];
    setTimeout(() => {
      this.toasts = this.toasts.filter((t) => t.id !== id);
    }, 4000);
  }

  navigate(r: RouteId) {
    this.route = r;
    this.sidebarOpen = false;
  }

  openTerminalAt(cwd: string) {
    this.terminalInitialCwd = cwd;
    this.navigate('terminal');
  }

  openFilesAt(path: string) {
    this.fileManagerTargetPath = path;
    this.navigate('files');
  }

  async checkAuth() {
    try {
      this.user = await api<MeInfo>('/auth/me');
      this.startMetricsStream();
    } catch {
      this.user = null;
    } finally {
      this.authChecked = true;
    }
  }

  async logout() {
    try {
      await api('/auth/logout', { method: 'POST' });
    } finally {
      this.stopMetricsStream();
      this.user = null;
    }
  }

  async startMetricsStream() {
    if (this.metricsWs) return;
    try {
      const snap = await api<SystemMetrics>('/system/metrics');
      this.pushMetrics(snap);
    } catch {
      // ignore
    }

    try {
      const ws = await createAuthenticatedWs('/ws/metrics');
      this.metricsWs = ws;
      ws.onmessage = (ev) => {
        try {
          const snap = JSON.parse(ev.data) as SystemMetrics;
          this.pushMetrics(snap);
        } catch {
          // ignore
        }
      };
      ws.onclose = () => {
        this.metricsWs = null;
        if (this.user) {
          setTimeout(() => this.startMetricsStream(), 3000);
        }
      };
    } catch {
      // retry silently
    }
  }

  stopMetricsStream() {
    if (this.metricsWs) {
      this.metricsWs.close();
      this.metricsWs = null;
    }
  }

  private pushMetrics(snap: SystemMetrics) {
    this.metrics = snap;
    this.cpuHistory = [...this.cpuHistory.slice(-29), snap.cpu_percent];
    this.ramHistory = [...this.ramHistory.slice(-29), snap.ram_percent];
    this.netRxHistory = [...this.netRxHistory.slice(-29), snap.net_rx_bytes_sec / 1024];
    this.netTxHistory = [...this.netTxHistory.slice(-29), snap.net_tx_bytes_sec / 1024];
  }
}

export const app = new AppStore();
