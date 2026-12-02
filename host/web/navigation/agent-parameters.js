// The parameters a drive opens its page with (`agentPage` in scripts/agent-launch.mjs): the carrier's, not the app's.
// The router keeps them on every History entry it writes under a drive and leaves them out of the app's launch route
// (LLP 1038), and the dev loop's reload restores them (host/web-js/dev.mjs), so a reload keeps the drive as it launched.
export const agentParameters = [
  "agent",
  "seed",
  "locale",
  "formatLocale",
  "timeZone",
  "epoch",
  "platform",
  "storage",
  "failFetch",
  "authFixture",
  "hatches"
];
/** `search`, a URL's query with or without its "?", without the parts whose name is in `drop`, then `set`'s pairs as a
 * form writes them. Every other part stays as written, where `URLSearchParams` would write the whole query again as a
 * form (`%20` as `+`, `,` as `%2C`): the app's query is the app's. A name is read as `URLSearchParams` reads it. The
 * result begins with "?" unless it is empty. */
export function editQuery(search, drop, set = []) {
  const query = search.replace(/^\?/, "");
  // The "&" keeps a part that begins with "?" whole: `URLSearchParams` drops a "?" that begins its input.
  const name = (part) => new URLSearchParams("&" + part).keys().next().value;
  const parts = (query ? query.split("&") : []).filter((part) => !drop.includes(name(part)));
  for (const pair of set) parts.push(String(new URLSearchParams([pair])));
  return parts.length ? "?" + parts.join("&") : "";
}
