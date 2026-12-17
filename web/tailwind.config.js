/** @type {import('tailwindcss').Config} */
export default {
  darkMode: 'class',
  content: ['./index.html', './src/**/*.{svelte,ts,js}'],
  theme: {
    extend: {
      colors: {
        bg: 'var(--bg)',
        surface: {
          lowest: 'var(--surface-lowest)',
          low: 'var(--surface-low)',
          DEFAULT: 'var(--surface)',
          high: 'var(--surface-high)',
          highest: 'var(--surface-highest)',
        },
        fg: {
          DEFAULT: 'var(--fg)',
          muted: 'var(--fg-muted)',
        },
        border: 'var(--border)',
        primary: {
          DEFAULT: 'var(--primary)',
          container: 'var(--primary-container)',
          fg: 'var(--on-primary)',
        },
        success: {
          DEFAULT: '#15803D',
          container: 'var(--success-container)',
          fg: 'var(--on-success-container)',
        },
        warning: {
          DEFAULT: '#B45309',
          container: 'var(--warning-container)',
          fg: 'var(--on-warning-container)',
        },
        danger: {
          DEFAULT: '#DC2626',
          container: 'var(--danger-container)',
          fg: 'var(--on-danger-container)',
        },
      },
      fontFamily: {
        sans: ['Inter', 'system-ui', '-apple-system', 'BlinkMacSystemFont', 'Segoe UI', 'sans-serif'],
        mono: ['JetBrains Mono', 'ui-monospace', 'SFMono-Regular', 'Menlo', 'Consolas', 'monospace'],
      },
      borderRadius: {
        xs: '4px',
        sm: '6px',
        DEFAULT: '8px',
        md: '12px',
      },
    },
  },
  plugins: [],
};
