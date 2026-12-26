/** Whether a plugin setting is a credential row (only those repeat the "get the key" help). */
export function isKeySetting(setting: { name: string; kind: string }): boolean {
  if (setting.kind === 'secret' || setting.kind === 'oauth') return true;
  return /(^|_)(api_?key|key|token|secret)($|_)/i.test(setting.name);
}
