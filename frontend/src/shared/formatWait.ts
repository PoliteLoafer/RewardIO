/** A waiting time in the largest unit that fits, rounded up: "45 seconds", "3 minutes". */
export function formatWait(secs: number): string {
  if (secs < 60) return plural(secs, 'second')
  if (secs < 3600) return plural(Math.ceil(secs / 60), 'minute')
  return plural(Math.ceil(secs / 3600), 'hour')
}

function plural(count: number, unit: string): string {
  return `${count} ${unit}${count === 1 ? '' : 's'}`
}
