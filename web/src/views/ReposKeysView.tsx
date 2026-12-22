import { useEffect, useMemo, useState } from "react";
import { ChevronDown, ChevronRight, Copy, ExternalLink } from "lucide-react";
import { api, buildTagRepoPath, formatBytes, toAbsoluteUrl } from "../api";
import type { DistroProfileDto, PublicKeyMeta, TagRecord, TagRepoResponse } from "../types";

export function ReposKeysView({
  profiles,
  tags,
  keys,
  onSelectTag,
  onOpenBuild,
  onNotify,
}: {
  profiles: DistroProfileDto[];
  tags: TagRecord[];
  keys: PublicKeyMeta[];
  onSelectTag?: (name: string) => void;
  onOpenBuild?: (buildId: string) => void;
  onNotify: (m: string) => void;
}) {
  const [selectedTagByProfile, setSelectedTagByProfile] = useState<Record<string, string>>({});
  const [repoByTag, setRepoByTag] = useState<Record<string, TagRepoResponse>>({});
  const [expandedByProfile, setExpandedByProfile] = useState<Record<string, boolean>>({});
  const [showAllByProfile, setShowAllByProfile] = useState<Record<string, boolean>>({});

  const copy = async (text: string) => {
    try {
      await navigator.clipboard.writeText(text);
      onNotify("Copied to clipboard");
    } catch {
      onNotify("Clipboard unavailable");
    }
  };

  const activeTagsToLoad = useMemo(() => {
    const names = new Set<string>();
    for (const p of profiles) {
      const profileTags = tags.filter((t) => t.distro_profile_id === p.id && !t.archived);
      const defaultTag =
        profileTags.find((t) => t.parent_tags.length === 0)?.name ?? profileTags[0]?.name;
      const chosen = selectedTagByProfile[p.id] ?? defaultTag;
      if (chosen && profileTags.some((t) => t.name === chosen)) {
        names.add(chosen);
      }
    }
    return Array.from(names).sort();
  }, [profiles, tags, selectedTagByProfile]);

  const activeTagsKey = activeTagsToLoad.join("\0");

  useEffect(() => {
    if (!activeTagsKey) return;
    let cancelled = false;
    const tagNames = activeTagsKey.split("\0").filter(Boolean);
    Promise.all(
      tagNames.map(async (tagName) => {
        try {
          const data = await api.tagRepo(tagName);
          return [tagName, data] as const;
        } catch {
          return null;
        }
      })
    ).then((results) => {
      if (cancelled) return;
      setRepoByTag((prev) => {
        const next = { ...prev };
        for (const item of results) {
          if (item) next[item[0]] = item[1];
        }
        return next;
      });
    });
    return () => {
      cancelled = true;
    };
  }, [activeTagsKey]);

  const findKeyForFamily = (family: DistroProfileDto["family"]) => {
    if (family === "rpm") return keys.find((k) => k.algo === "gpg-rpm");
    if (family === "apk") return keys.find((k) => k.algo === "abuild-rsa");
    return keys[0];
  };

  const buildSnippet = (p: DistroProfileDto, tagName: string) => {
    const origin = window.location.origin;
    const key = findKeyForFamily(p.family);
    const keyUrl = key ? `${origin}/keys/${key.id}.pub` : `${origin}/keys/<public-key>.pub`;
    const repoPath = buildTagRepoPath(p.id, tagName);
    const repoUrl = `${origin}${repoPath}`;
    const repoUrlNoSlash = repoUrl.replace(/\/$/, "");

    if (p.family === "rpm") {
      return [
        `[buildit-${p.id}-${tagName}]`,
        `name=buildit ${p.display_name} (${tagName})`,
        `baseurl=${repoUrl}`,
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
        repoUrlNoSlash,
        ...(key ? [`# signing key: ${keyUrl}`] : []),
        ...(upstream ? [upstream] : []),
      ].join("\n");
    }

    return [
      `# ${p.display_name} (${p.family}) repository`,
      `repo_url=${repoUrl}`,
      `mirrorlist=${repoUrl}mirrorlist`,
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
          const hasConfiguredTag = profileTags.some((t) => t.name === activeTag);
          const repoPath = buildTagRepoPath(p.id, activeTag);
          const fullRepoUrl = toAbsoluteUrl(repoPath);
          const snippet = buildSnippet(p, activeTag);
          const repoListing = hasConfiguredTag ? repoByTag[activeTag] : undefined;
          const repoPkgs = repoListing?.packages ?? [];
          const expanded = expandedByProfile[p.id] ?? true;
          const showAll = showAllByProfile[p.id] ?? false;
          const visiblePkgs = showAll ? repoPkgs : repoPkgs.slice(0, 5);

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
                <div className="flex flex-wrap items-center gap-2">
                  {profileTags.length > 0 && (
                    <select
                      aria-label={`Select tag for ${p.display_name}`}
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
                    Copy Config
                  </button>
                </div>
              </div>

              <div className="flex flex-wrap items-center justify-between gap-2 px-3 py-2 rounded-md bg-gray-50 border border-gray-200 text-xs">
                <a
                  href={repoPath}
                  target="_blank"
                  rel="noreferrer"
                  className="font-mono text-[11px] text-blue-600 hover:text-blue-700 hover:underline break-all inline-flex items-center gap-1 min-w-0"
                >
                  <span>{fullRepoUrl}</span>
                  <ExternalLink className="w-3 h-3 shrink-0" />
                </a>
                <div className="flex items-center gap-2 shrink-0">
                  <button
                    type="button"
                    onClick={() => copy(fullRepoUrl)}
                    className="inline-flex items-center gap-1 text-[11px] font-medium text-gray-600 hover:text-gray-900"
                  >
                    <Copy className="w-3 h-3" />
                    Copy URL
                  </button>
                  {hasConfiguredTag && onSelectTag && (
                    <button
                      type="button"
                      onClick={() => onSelectTag(activeTag)}
                      className="text-[11px] font-medium text-blue-600 hover:text-blue-700"
                    >
                      Tag Detail →
                    </button>
                  )}
                </div>
              </div>

              <pre className="bg-gray-50 border border-gray-200 rounded-md p-3 font-mono text-[11px] overflow-x-auto text-gray-700">
                {snippet}
              </pre>

              {hasConfiguredTag && (
                <div className="border border-gray-200 rounded-md overflow-hidden">
                  <div className="px-3 py-2 bg-gray-50 border-b border-gray-200 flex items-center justify-between gap-2 text-xs">
                    <button
                      type="button"
                      onClick={() =>
                        setExpandedByProfile((prev) => ({ ...prev, [p.id]: !expanded }))
                      }
                      className="inline-flex items-center gap-1 font-medium text-gray-800 hover:text-gray-900"
                    >
                      {expanded ? (
                        <ChevronDown className="w-3.5 h-3.5 text-gray-500" />
                      ) : (
                        <ChevronRight className="w-3.5 h-3.5 text-gray-500" />
                      )}
                      <span>Published Packages ({repoPkgs.length})</span>
                    </button>
                    {repoListing && repoListing.total_size_bytes > 0 && (
                      <span className="font-mono text-[11px] text-gray-500">
                        {formatBytes(repoListing.total_size_bytes)}
                      </span>
                    )}
                  </div>
                  {!expanded ? null : repoPkgs.length === 0 ? (
                    <div className="px-3 py-2.5 text-xs text-gray-500">
                      No published packages in <span className="font-mono">{activeTag}</span> yet.
                    </div>
                  ) : (
                    <div className="divide-y divide-gray-100">
                      {visiblePkgs.map((pkg) => {
                        const pkgUrl = toAbsoluteUrl(pkg.download_url);
                        return (
                          <div
                            key={pkg.path}
                            className="px-3 py-2 flex flex-col sm:flex-row sm:items-center justify-between gap-2 text-xs"
                          >
                            <div className="min-w-0 space-y-0.5">
                              <div className="flex flex-wrap items-center gap-1.5">
                                <a
                                  href={pkg.download_url}
                                  download={pkg.filename}
                                  className="font-mono font-medium text-blue-600 hover:text-blue-700 hover:underline break-all"
                                >
                                  {pkg.filename}
                                </a>
                                {pkg.arch && (
                                  <span className="font-mono text-[10px] px-1 py-0.5 rounded bg-gray-100 text-gray-600">
                                    {pkg.arch}
                                  </span>
                                )}
                                {pkg.size_bytes !== null && (
                                  <span className="font-mono text-[10px] text-gray-400">
                                    {formatBytes(pkg.size_bytes)}
                                  </span>
                                )}
                              </div>
                              <div className="font-mono text-[10px] text-gray-500 break-all">
                                {pkgUrl}
                                {pkg.nvr && pkg.build_id && onOpenBuild && (
                                  <>
                                    {" · "}
                                    <button
                                      type="button"
                                      onClick={() => onOpenBuild(pkg.build_id!)}
                                      className="text-blue-600 hover:underline"
                                    >
                                      {pkg.nvr}
                                    </button>
                                  </>
                                )}
                              </div>
                            </div>
                            <div className="flex items-center gap-2 shrink-0">
                              <button
                                type="button"
                                onClick={() => copy(pkgUrl)}
                                className="inline-flex items-center gap-1 px-2 py-0.5 rounded border border-gray-200 bg-white text-[11px] text-gray-700 hover:bg-gray-50"
                              >
                                <Copy className="w-3 h-3" />
                                Copy URL
                              </button>
                              <a
                                href={pkg.download_url}
                                download={pkg.filename}
                                className="text-[11px] font-medium text-blue-600 hover:text-blue-700"
                              >
                                Download
                              </a>
                            </div>
                          </div>
                        );
                      })}
                      {!showAll && repoPkgs.length > visiblePkgs.length && (
                        <div className="px-3 py-2 bg-gray-50 text-center">
                          <button
                            type="button"
                            onClick={() =>
                              setShowAllByProfile((prev) => ({ ...prev, [p.id]: true }))
                            }
                            className="text-xs font-medium text-blue-600 hover:text-blue-700"
                          >
                            Show all {repoPkgs.length} packages
                          </button>
                        </div>
                      )}
                    </div>
                  )}
                </div>
              )}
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
