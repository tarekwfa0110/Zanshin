const MAX_ALLOWED_WEBSITES = 4000;

function normalizeWebsiteDomain(input: string): string | null {
  const trimmed = input.trim();
  if (!trimmed) return null;

  let withoutScheme = trimmed;
  const schemeSeparator = trimmed.indexOf("://");
  if (schemeSeparator !== -1) {
    const scheme = trimmed.slice(0, schemeSeparator).toLowerCase();
    if (scheme !== "http" && scheme !== "https") return null;
    withoutScheme = trimmed.slice(schemeSeparator + 3);
  }

  const authority = withoutScheme.split(/[/?#]/, 1)[0] ?? "";
  if (!authority || authority.includes("@") || authority.includes("\\")) return null;

  let host = authority;
  const portSeparator = authority.lastIndexOf(":");
  if (portSeparator !== -1) {
    const possibleHost = authority.slice(0, portSeparator);
    const port = authority.slice(portSeparator + 1);
    if (possibleHost.includes(":") || !port || !/^\d+$/.test(port)) return null;
    const portNumber = Number(port);
    if (!Number.isInteger(portNumber) || portNumber < 1 || portNumber > 65535) return null;
    host = possibleHost;
  }

  const domain = host.replace(/\.$/, "").toLowerCase();
  if (!domain || domain.length > 253 || !/^[\x00-\x7F]+$/.test(domain)) return null;
  const labels = domain.split(".");
  if (
    labels.some(
      (label) =>
        !label ||
        label.length > 63 ||
        !/^[a-z0-9](?:[a-z0-9-]*[a-z0-9])?$/.test(label),
    )
  ) {
    return null;
  }
  return domain;
}

/** Canonical enforced domains for stored entries, plus how many were omitted. */
export function canonicalizeWebsites(entries: readonly string[]): {
  websites: string[];
  omitted: number;
} {
  const websites: string[] = [];
  const seen = new Set<string>();
  let omitted = 0;

  for (const entry of entries) {
    const domain = normalizeWebsiteDomain(entry);
    if (!domain) {
      omitted += 1;
      continue;
    }
    if (seen.has(domain)) continue;
    if (websites.length >= MAX_ALLOWED_WEBSITES) {
      omitted += 1;
      continue;
    }
    seen.add(domain);
    websites.push(domain);
  }

  return { websites, omitted };
}
