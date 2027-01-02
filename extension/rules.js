export function normalizeDomain(input) {
  if (typeof input !== "string") throw new Error("Website entries must be text.");
  let value = input.trim().toLowerCase();
  if (!value) throw new Error("Website entries cannot be empty.");

  if (value.includes("://")) {
    let parsed;
    try {
      parsed = new URL(value);
    } catch {
      throw new Error(`Invalid website domain: ${input}`);
    }
    if (!["http:", "https:"].includes(parsed.protocol)) {
      throw new Error(`Only HTTP and HTTPS websites are supported: ${input}`);
    }
    if (parsed.username || parsed.password) {
      throw new Error(`Website entries cannot contain credentials: ${input}`);
    }
    value = parsed.hostname;
  } else {
    if (value.includes("@") || value.includes("\\")) {
      throw new Error(`Enter a domain, not a URL with credentials or a path escape: ${input}`);
    }
    const authority = value.split(/[/?#]/, 1)[0];
    const [host, port, extra] = authority.split(":");
    if (!authority || extra !== undefined) {
      throw new Error(`Invalid website domain: ${input}`);
    }
    if (port !== undefined) {
      if (!/^\d+$/.test(port) || Number(port) < 1 || Number(port) > 65535) {
        throw new Error(`Website "${input}" has an invalid port.`);
      }
    }
    value = host;
  }

  value = value.replace(/\.$/, "");
  if (!value || value.length > 253 || !/^[\x00-\x7F]+$/.test(value)) {
    throw new Error(`Invalid website domain: ${input}`);
  }

  const labels = value.split(".");
  if (labels.some((label) =>
    !label || label.length > 63 || !/^[a-z0-9](?:[a-z0-9-]*[a-z0-9])?$/.test(label)
  )) {
    throw new Error(`Invalid website domain: ${input}`);
  }
  return value;
}

const BLOCKED_RESOURCE_TYPES = [
  "main_frame", "sub_frame", "stylesheet", "script", "image", "font", "object",
  "xmlhttprequest", "ping", "csp_report", "media", "websocket", "other",
];

export function normalizeWebsites(websites) {
  if (!Array.isArray(websites)) throw new Error("Allowed websites must be a list.");
  const domains = [...new Set(websites.map(normalizeDomain))];
  if (domains.length > 4000) {
    throw new Error("This session has too many allowed websites (maximum 4,000).");
  }
  return domains;
}

export function createSessionRules(websites) {
  const domains = normalizeWebsites(websites);

  const rules = [
    {
      id: 1,
      priority: 1,
      action: { type: "block" },
      condition: {
        urlFilter: "|http://",
        resourceTypes: BLOCKED_RESOURCE_TYPES,
      },
    },
    {
      id: 2,
      priority: 1,
      action: { type: "block" },
      condition: {
        urlFilter: "|https://",
        resourceTypes: BLOCKED_RESOURCE_TYPES,
      },
    },
    ...domains.map((domain, index) => ({
      id: 100 + index,
      priority: 2,
      action: { type: "allow" },
      condition: {
        requestDomains: [domain],
        resourceTypes: BLOCKED_RESOURCE_TYPES,
      },
    })),
  ];
  return rules;
}
