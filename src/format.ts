/** Decimal units, the same as Finder. */
export function size(bytes: number): string {
  if (bytes < 1000) return bytes === 0 ? "0 KB" : "1 KB";
  const units = ["KB", "MB", "GB", "TB"];
  let i = -1;
  let n = bytes;
  do {
    n /= 1000;
    i++;
  } while (n >= 999.5 && i < units.length - 1);
  return `${n.toFixed(i < 1 || n >= 99.95 ? 0 : n >= 9.995 || i === 1 ? 1 : 2)} ${units[i]}`;
}

export const count = (n: number) => n.toLocaleString("en-US");

export const plural = (n: number, one: string, many = `${one}s`) => `${count(n)} ${n === 1 ? one : many}`;

export function percent(part: number, whole: number): string {
  if (whole <= 0) return "0%";
  const p = (part / whole) * 100;
  return p > 0 && p < 0.1 ? "<0.1%" : `${p.toFixed(p < 10 ? 1 : 0)}%`;
}

export function ago(unix: number, now = Date.now() / 1000): string {
  const s = Math.max(0, now - unix);
  if (s < 60) return "just now";
  if (s < 3600) return `${plural(Math.floor(s / 60), "minute")} ago`;
  if (s < 86400) return `${plural(Math.floor(s / 3600), "hour")} ago`;
  const days = Math.floor(s / 86400);
  if (days < 60) return `${plural(days, "day")} ago`;
  if (days < 730) return `${Math.floor(days / 30.4)} months ago`;
  return `${Math.floor(days / 365)} years ago`;
}

/** Shortens the home folder to ~. */
export const tidy = (path: string, home: string) =>
  path === home || path.startsWith(`${home}/`) ? `~${path.slice(home.length)}` : path;

/** True when shared copies make the freed space clearly smaller than the listed size. */
export const differs = (listed: number, frees: number) => listed - frees > Math.max(listed * 0.02, 1e6);
