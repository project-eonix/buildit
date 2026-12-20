import { useState } from "react";
import { Copy } from "lucide-react";
import type { DistroProfileDto, PublicKeyMeta, TagRecord } from "../types";

export function ReposKeysView({
  profiles,
  tags,
  keys,
  onNotify,
}: {
  profiles: DistroProfileDto[];
  tags: TagRecord[];
  keys: PublicKeyMeta[];
  onNotify: (m: string) => void;
}) {
  const [selectedTagByProfile, setSelectedTagByProfile] = useState<Record<string, string>>({});

  const copy = async (text: string) => {
    try {
      await navigator.clipboard.writeText(text);
      onNotify("Copied to clipboard");
    } catch {
      onNotify("Clipboard unavailable");
    }
  };

  const findKeyForFamily = (family: DistroProfileDto["family"]) => {
    if (family === "rpm") return keys.find((k) => k.algo === "gpg-rpm");
    if (family === "apk") return keys.find((k) => k.algo === "abuild-rsa");
    return keys[0];
  };

  const buildSnippet = (p: DistroProfileDto, tagName: string) => {
    const origin = window.location.origin;
    const key = findKeyForFamily(p.family);
    const keyUrl = key ? `${origin}/keys/${key.id}.pub` : `${origin}/keys/<public-key>.pub`;

    if (p.family === "rpm") {
      return [
        `[buildit-${p.id}-${tagName}]`,
        `name=buildit ${p.display_name} (${tagName})`,
        `baseurl=${origin}/repo/${p.id}/${tagName}/`,
        `enabled=1`,
        `gpgcheck=${key ? 1 : 0}`,
        ...(key ? [`gpgkey=${keyUrl}`] : []),
      ].join("\n");
    }

    if (p.family === "apk") {
      const upstream = p.repositories
        .filter((r) => r.enabled)
        .map((r) => `# upstream (${r.name}): ${r.url_template.replace("{version}", p.version)}`)
        .join("\n");
      return [
        `${origin}/repo/${p.id}/${tagName}`,
        ...(key ? [`# signing key: ${keyUrl}`] : []),
        ...(upstream ? [upstream] : []),
      ].join("\n");
    }

    return [
      `# ${p.display_name} (${p.family}) repository`,
      `repo_url=${origin}/repo/${p.id}/${tagName}/`,
      `mirrorlist=${origin}/repo/${p.id}/${tagName}/mirrorlist`,
      ...(key ? [`public_key=${keyUrl}`] : []),
    ].join("\n");
  };

  return (
    <div className="space-y-6">
      <div className="grid grid-cols-1 lg:grid-cols-2 gap-4">
        {profiles.map((p) => {
          const profileTags = tags.filter((t) => t.distro_profile_id === p.id && !t.archived);
          const defaultTag =
            profileTags.find((t) => t.parent_tags.length === 0)?.name ??
            profileTags[0]?.name ??
            `${p.id}-release`;
          const activeTag = selectedTagByProfile[p.id] ?? defaultTag;
          const snippet = buildSnippet(p, activeTag);

          return (
            <div
              key={p.id}
              className="border border-gray-200 rounded-lg p-4 sm:p-5 bg-white space-y-3 min-w-0"
            >
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div className="min-w-0">
                  <span className="text-sm font-semibold text-gray-900">{p.display_name}</span>
                  <span className="ml-2 font-mono text-[10px] px-1.5 py-0.5 rounded bg-gray-100 text-gray-600">
                    {p.family}
                  </span>
                </div>
                <div className="flex items-center gap-2">
                  {profileTags.length > 0 && (
                    <select
                      value={activeTag}
                      onChange={(e) =>
                        setSelectedTagByProfile((prev) => ({ ...prev, [p.id]: e.target.value }))
                      }
                      className="border border-gray-200 rounded px-2 py-1 text-[11px] font-mono bg-white"
                    >
                      {profileTags.map((t) => (
                        <option key={t.id} value={t.name}>
                          {t.name}
                        </option>
                      ))}
                    </select>
                  )}
                  <button
                    type="button"
                    onClick={() => copy(snippet)}
                    className="inline-flex shrink-0 items-center gap-1 text-xs text-gray-600 hover:text-gray-900"
                  >
                    <Copy className="w-3.5 h-3.5" />
                    Copy
                  </button>
                </div>
              </div>
              <pre className="bg-gray-50 border border-gray-200 rounded-md p-3 font-mono text-[11px] overflow-x-auto text-gray-700">
                {snippet}
              </pre>
            </div>
          );
        })}
      </div>

      <div className="border border-gray-200 rounded-lg overflow-hidden bg-white">
        <div className="px-4 sm:px-5 py-3 border-b border-gray-200 text-sm font-semibold">
          Signing Public Keys (private keys stay isolated in buildit-signer)
        </div>
        <div className="divide-y divide-gray-200">
          {keys.length === 0 ? (
            <div className="px-4 sm:px-5 py-4 text-xs text-gray-500">
              No public keys discovered. Mount or place public key files in the configured{" "}
              <code>signer.public_keys_dir</code> directory.
            </div>
          ) : (
            keys.map((k) => (
              <div
                key={k.id}
                className="px-4 sm:px-5 py-3 flex flex-col sm:flex-row sm:items-center justify-between gap-2 text-xs"
              >
                <div className="min-w-0">
                  <div className="font-medium text-gray-900 flex flex-wrap items-center gap-2">
                    <span>{k.name}</span>
                    <span className="font-mono text-[10px] px-1.5 py-0.5 rounded bg-gray-100">
                      {k.algo}
                    </span>
                  </div>
                  <div className="font-mono text-gray-500 mt-0.5 break-all">
                    fp: {k.fingerprint}
                  </div>
                </div>
                <a
                  href={`/keys/${encodeURIComponent(k.id)}.pub`}
                  target="_blank"
                  rel="noreferrer"
                  className="text-blue-600 hover:text-blue-700 font-medium shrink-0"
                >
                  Download .pub
                </a>
              </div>
            ))
          )}
        </div>
      </div>
    </div>
  );
}
