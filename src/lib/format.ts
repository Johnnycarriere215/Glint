// Small formatting helpers shared by the pages.

/** 0:07, 1:00, 1:02:03 */
export function duration(seconds: number): string {
  const s = Math.max(0, Math.round(seconds));
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const r = s % 60;
  const mm = h ? String(m).padStart(2, "0") : String(m);
  return `${h ? `${h}:` : ""}${mm}:${String(r).padStart(2, "0")}`;
}

/** 12.34 → "0:12.3" (player readouts) */
export function preciseTime(seconds: number): string {
  const s = Math.max(0, seconds);
  const m = Math.floor(s / 60);
  const r = s - m * 60;
  return `${m}:${r.toFixed(1).padStart(4, "0")}`;
}

export function size(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  const units = ["KB", "MB", "GB", "TB"];
  let v = bytes / 1024;
  let i = 0;
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024;
    i++;
  }
  return `${v >= 100 ? v.toFixed(0) : v.toFixed(1)} ${units[i]}`;
}

const timeFmt = new Intl.DateTimeFormat(undefined, { hour: "numeric", minute: "2-digit" });
const dayFmt = new Intl.DateTimeFormat(undefined, { month: "short", day: "numeric" });
const yearFmt = new Intl.DateTimeFormat(undefined, { month: "short", day: "numeric", year: "numeric" });

/** "Today, 11:15 PM", "Yesterday, 9:02 AM", "Dec 4, 9:02 AM" */
export function when(ms: number): string {
  const d = new Date(ms);
  const now = new Date();
  const startOf = (x: Date) => new Date(x.getFullYear(), x.getMonth(), x.getDate()).getTime();
  const days = Math.round((startOf(now) - startOf(d)) / 86_400_000);
  const t = timeFmt.format(d);
  if (days === 0) return `Today, ${t}`;
  if (days === 1) return `Yesterday, ${t}`;
  if (d.getFullYear() === now.getFullYear()) return `${dayFmt.format(d)}, ${t}`;
  return yearFmt.format(d);
}

/** "5:54 PM" */
export function clock(ms: number): string {
  return timeFmt.format(new Date(ms));
}

/** Local midnight of the day `ms` falls on. */
export function dayStart(ms: number): number {
  const d = new Date(ms);
  return new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
}

const weekdayFmt = new Intl.DateTimeFormat(undefined, { weekday: "long" });
const longDayFmt = new Intl.DateTimeFormat(undefined, { weekday: "long", month: "long", day: "numeric" });
const longYearFmt = new Intl.DateTimeFormat(undefined, { month: "long", day: "numeric", year: "numeric" });

/** "Today", "Yesterday", "Thursday", "Monday, November 30", "June 2, 2025" */
export function dayLabel(ms: number): string {
  const days = Math.round((dayStart(Date.now()) - dayStart(ms)) / 86_400_000);
  const d = new Date(ms);
  if (days === 0) return "Today";
  if (days === 1) return "Yesterday";
  if (days > 1 && days < 7) return weekdayFmt.format(d);
  if (d.getFullYear() === new Date().getFullYear()) return longDayFmt.format(d);
  return longYearFmt.format(d);
}

/** 1920×1080 at 60 fps → "1080p60"; non-standard sizes fall back to WxH. */
export function resLabel(width: number, height: number, fps?: number): string {
  if (!width || !height) return "";
  const std = [480, 720, 1080, 1440, 2160];
  const base = std.includes(height) ? `${height}p` : `${width}×${height}`;
  return fps ? `${base}${Math.round(fps)}` : base;
}

/** The accelerator split into keycaps: "Ctrl+Shift+F8" → ["Ctrl", "Shift", "F8"]. */
export function keycaps(accel: string): string[] {
  return accel
    .split("+")
    .map((k) => k.trim())
    .filter(Boolean)
    .map((k) => {
      const l = k.toLowerCase();
      // Linux desktops call the Windows key "Super".
      if ((l === "super" || l === "meta") && document.documentElement.dataset.platform === "linux") return "Super";
      return KEY_LABELS[l] ?? k;
    });
}

const KEY_LABELS: Record<string, string> = {
  control: "Ctrl",
  ctrl: "Ctrl",
  commandorcontrol: "Ctrl",
  cmdorctrl: "Ctrl",
  alt: "Alt",
  option: "Alt",
  shift: "Shift",
  super: "Win",
  meta: "Win",
  space: "Space",
  printscreen: "PrtSc",
  pageup: "PgUp",
  pagedown: "PgDn",
  escape: "Esc",
};
