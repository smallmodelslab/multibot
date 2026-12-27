// Where Multibot is on the internet (relay/): the webhooks' relay, and
// Multibot Cloud.
export const relay = (
  process.env.MULTIBOTS_RELAY ?? "https://hooks.wrkrsh.com"
).replace(/\/+$/, "");
