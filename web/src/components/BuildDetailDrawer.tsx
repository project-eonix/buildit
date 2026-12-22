import { useEffect, useMemo, useState } from "react";
import { Copy, ExternalLink, X } from "lucide-react";
import {
  api,
  buildTagRepoPath,
  formatBytes,
  formatShortHash,
  formatTimestamp,
  toAbsoluteUrl,
} from "../api";
import { useEscape } from "../hooks/useKeyboardShortcuts";
import { InstalledPackagesPanel } from "./InstalledPackagesPanel";
import { StatusBadge } from "./StatusBadge";
import type {
  BuildDiagnostics,
  BuildRecord,
  InstalledPackage,
  LogEntry,
  ReproReport,
  TagRecord,
} from "../types";

type DrawerTab = "logs" | "snapshots" | "packages" | "artifacts" | "supply_chain" | "dockerfiles";

const TERMINAL_STATES = new Set(["succeeded", "failed", "canceled"]);

export function BuildDetailDrawer({
  build,
  tags,
  onClose,
  onRefresh,
  onNotify,
  onLookupImpact,
  onSelectPackage,
  onSelectTarget,
  onSelectTag,
}: {
  build: BuildRecord;
  tags: TagRecord[];
  onClose: () => void;
  onRefresh: () => void;
  onNotify: (m: string) => void;
  onLookupImpact: (pkgName: string, version?: string) => void;
  onSelectPackage?: (name: string) => void;
  onSelectTarget?: (name: string) => void;
  onSelectTag?: (name: string) => void;
}) {
  useEscape(onClose);
  const [tab, setTab] = useState<DrawerTab>("logs");
  const [logs, setLogs] = useState<LogEntry[]>([]);
  const [logsLoading, setLogsLoading] = useState(true);
  const [diag, setDiag] = useState<BuildDiagnostics | null>(null);
  const [repros, setRepros] = useState<ReproReport[]>([]);
  const [fallbackPackages, setFallbackPackages] = useState<InstalledPackage[] | null>(null);
  const [loadingFallbackPkgs, setLoadingFallbackPkgs] = useState(false);
  const [pkgLayer, setPkgLayer] = useState<"buildroot" | "base">("buildroot");
  const [showRawManifest, setShowRawManifest] = useState(false);

  const promotableTags = useMemo(
    () =>
      tags.filter(
        (t) =>
          t.distro_profile_id === build.distro_profile_id &&
          !t.archived &&
          !build.tags.includes(t.name)
      ),
    [tags, build.distro_profile_id, build.tags]
  );
  const [promoteTag, setPromoteTag] = useState("");

  useEffect(() => {
    if (promotableTags.length > 0 && !promotableTags.some((t) => t.name === promoteTag)) {
      setPromoteTag(promotableTags[0].name);
    } else if (promotableTags.length === 0) {
      setPromoteTag("");
    }
  }, [promotableTags, promoteTag]);

  const isActive = !TERMINAL_STATES.has(build.state);

  useEffect(() => {
    let cancelled = false;
    setLogs([]);
    setLogsLoading(true);
    setFallbackPackages(null);
    setPkgLayer("buildroot");

    api
      .buildLogs(build.id)
      .then((entries) => {
        if (!cancelled) setLogs(entries);
      })
      .catch(() => {})
      .finally(() => {
        if (!cancelled) setLogsLoading(false);
      });

    api.diagnostics(build.id).then(setDiag).catch(() => {});
    api.reproReports(build.id).then(setRepros).catch(() => {});

    return () => {
      cancelled = true;
    };
  }, [build.id]);

  // Open SSE live stream only while the build is still active.
  useEffect(() => {
    if (!isActive) return;
    const es = new EventSource(`/api/v1/builds/${encodeURIComponent(build.id)}/logs/stream`);
    es.onmessage = (evt) => {
      try {
        const entry = JSON.parse(evt.data) as LogEntry;
        setLogs((prev) => (prev.some((l) => l.id === entry.id) ? prev : [...prev, entry]));
        setLogsLoading(false);
      } catch {
        // ignore malformed line
      }
    };
    es.addEventListener("done", () => {
      setLogsLoading(false);
      es.close();
    });
    return () => es.close();
  }, [build.id, isActive]);

  // If manifest has no inline installed_packages yet but build has an env_key,
  // lazily load the package inventory from /api/v1/env-images/{env_key}/packages.
  useEffect(() => {
    const manifestPkgs = build.manifest?.installed_packages ?? [];
    if (tab !== "packages" || manifestPkgs.length > 0 || !build.env_key || fallbackPackages !== null) {
      return;
    }
    setLoadingFallbackPkgs(true);
    api
      .envImagePackages(build.env_key)
      .then((res) => setFallbackPackages(res.installed_packages))
      .catch(() => setFallbackPackages([]))
      .finally(() => setLoadingFallbackPkgs(false));
  }, [tab, build.manifest?.installed_packages, build.env_key, fallbackPackages]);

  const buildrootPackages = useMemo(() => {
    const fromManifest = build.manifest?.installed_packages ?? [];
    if (fromManifest.length > 0) return fromManifest;
    return fallbackPackages ?? [];
  }, [build.manifest?.installed_packages, fallbackPackages]);

  const basePackages = build.manifest?.base_installed_packages ?? [];
  const activePackages = pkgLayer === "base" ? basePackages : buildrootPackages;
  const internalRepos = build.manifest?.internal_repos ?? [];

  const copyText = async (val: string) => {
    try {
      await navigator.clipboard.writeText(val);
      onNotify("Copied to clipboard");
    } catch {
      onNotify("Clipboard unavailable");
    }
  };

  const canPromote = !build.is_scratch && build.state === "succeeded" && promotableTags.length > 0;

  return (
    <div
      className="fixed inset-0 z-50 bg-black/25 flex justify-end"
      onClick={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-label={`Build details for ${build.nvr}`}
        className="w-full sm:max-w-3xl bg-white border-l border-gray-200 h-full flex flex-col shadow-xl"
      >
        {/* Header */}
        <div className="px-4 sm:px-6 py-4 border-b border-gray-200 space-y-3">
          <div className="flex items-start justify-between gap-3">
            <div className="min-w-0">
              <div className="flex flex-wrap items-center gap-2">
                <span className="font-mono text-sm font-semibold text-gray-900 break-all">
                  {build.nvr}
                </span>
                <StatusBadge state={build.state} />
                {build.is_scratch && (
                  <span className="text-[10px] font-mono px-1.5 py-0.5 rounded bg-gray-100 text-gray-600 border border-gray-200">
                    scratch
                  </span>
                )}
              </div>
              <div className="text-xs text-gray-500 mt-1 font-mono break-all flex flex-wrap items-center gap-x-1.5 gap-y-0.5">
                {onSelectPackage ? (
                  <button
                    type="button"
                    onClick={() => {
                      onClose();
                      onSelectPackage(build.package_name);
                    }}
                    className="text-blue-600 hover:text-blue-700 hover:underline"
                  >
                    {build.package_name}
                  </button>
                ) : (
                  <span>{build.package_name}</span>
                )}
                <span>·</span>
                <span>{build.distro_profile_id}</span>
                <span>·</span>
                <span>{build.arches.join(", ") || "default"}</span>
                <span>·</span>
                {onSelectTarget ? (
                  <button
                    type="button"
                    onClick={() => {
                      onClose();
                      onSelectTarget(build.target_name);
                    }}
                    className="text-blue-600 hover:text-blue-700 hover:underline"
                  >
                    {build.target_name}
                  </button>
                ) : (
                  <span>{build.target_name}</span>
                )}
                {build.source_commit ? (
                  <>
                    <span>·</span>
                    <span>{build.source_commit.slice(0, 7)}</span>
                  </>
                ) : null}
              </div>
              {build.tags.length > 0 && (
                <div className="flex flex-wrap gap-1 mt-1.5">
                  {build.tags.map((tg) =>
                    onSelectTag ? (
                      <button
                        key={tg}
                        type="button"
                        onClick={() => {
                          onClose();
                          onSelectTag(tg);
                        }}
                        className="font-mono text-[10px] px-1.5 py-0.5 rounded bg-gray-50 border border-gray-200 text-gray-700 hover:border-blue-300 hover:text-blue-700"
                      >
                        {tg}
                      </button>
                    ) : (
                      <span
                        key={tg}
                        className="font-mono text-[10px] px-1.5 py-0.5 rounded bg-gray-50 border border-gray-200 text-gray-700"
                      >
                        {tg}
                      </span>
                    )
                  )}
                </div>
              )}
              <div className="text-[11px] text-gray-400 font-mono mt-0.5 break-all">
                id: {build.id}
              </div>
            </div>
            <button
              type="button"
              onClick={onClose}
              aria-label="Close build details"
              className="p-1.5 rounded-md text-gray-400 hover:text-gray-700 hover:bg-gray-100 shrink-0"
            >
              <X className="w-4 h-4" />
            </button>
          </div>

          {/* Action bar */}
          <div className="flex flex-wrap items-center gap-2">
            {canPromote && (
              <div className="inline-flex items-center gap-1.5 max-w-full">
                <select
                  value={promoteTag}
                  onChange={(e) => setPromoteTag(e.target.value)}
                  className="border border-gray-200 rounded-md px-2 py-1 text-xs font-mono bg-white max-w-[180px]"
                >
                  {promotableTags.map((t) => (
                    <option key={t.id} value={t.name}>
                      {t.name}
                    </option>
                  ))}
                </select>
                <button
                  type="button"
                  onClick={async () => {
                    if (!promoteTag) return;
                    try {
                      await api.promote(promoteTag, build.id);
                      onNotify(`Promoted ${build.nvr} → ${promoteTag}`);
                      onRefresh();
                    } catch (err) {
                      onNotify((err as Error).message);
                    }
                  }}
                  className="px-2.5 py-1 text-xs font-medium rounded-md bg-blue-600 text-white hover:bg-blue-700"
                >
                  Promote
                </button>
              </div>
            )}
            <button
              type="button"
              onClick={async () => {
                try {
                  await api.rebuild(build.id);
                  onNotify("Triggered scratch rebuild");
                  onRefresh();
                } catch (err) {
                  onNotify((err as Error).message);
                }
              }}
              className="px-2.5 py-1 text-xs font-medium border border-gray-200 rounded-md hover:bg-gray-50 text-gray-700"
            >
              Rebuild
            </button>
            {isActive && (
              <button
                type="button"
                onClick={async () => {
                  try {
                    await api.cancel(build.id);
                    onNotify(`Canceled ${build.nvr}`);
                    onRefresh();
                  } catch (err) {
                    onNotify((err as Error).message);
                  }
                }}
                className="px-2.5 py-1 text-xs font-medium border border-rose-200 rounded-md hover:bg-rose-50 text-rose-600"
              >
                Cancel
              </button>
            )}
          </div>
        </div>

        {/* Tabs */}
        <div className="px-4 sm:px-6 border-b border-gray-200 flex flex-wrap sm:flex-nowrap gap-x-4 gap-y-0.5 sm:gap-5 sm:overflow-x-auto bg-white">
          {(
            [
              ["logs", isActive ? "Live Logs" : "Logs"],
              ["snapshots", "Snapshots"],
              ["packages", `Packages (${buildrootPackages.length})`],
              ["artifacts", `Artifacts (${build.artifacts.length})`],
              ["supply_chain", "Supply Chain"],
              ["dockerfiles", "Dockerfiles"],
            ] as const
          ).map(([key, label]) => (
            <button
              key={key}
              type="button"
              onClick={() => setTab(key)}
              className={`py-2 sm:py-2.5 text-xs font-medium border-b-2 transition-colors whitespace-nowrap ${
                tab === key
                  ? "border-blue-600 text-blue-600"
                  : "border-transparent text-gray-500 hover:text-gray-900"
              }`}
            >
              {label}
            </button>
          ))}
        </div>

        {/* Body */}
        <div className="p-4 sm:p-6 overflow-y-auto flex-1 bg-white">
          {tab === "logs" && (
            <div className="bg-gray-50 border border-gray-200 rounded-md p-3 sm:p-4 font-mono text-xs space-y-1 overflow-x-auto">
              {build.error_summary && (
                <div className="mb-2 p-2.5 rounded border border-rose-200 bg-rose-50 text-rose-700 font-sans text-xs">
                  {build.error_summary}
                </div>
              )}
              {logsLoading ? (
                <div className="text-gray-400">Loading logs...</div>
              ) : logs.length === 0 ? (
                <div className="text-gray-500">
                  {isActive
                    ? "Waiting for live build logs..."
                    : "No persisted logs recorded for this build."}
                </div>
              ) : (
                logs.map((l) => (
                  <div key={l.id} className="whitespace-pre-wrap break-words text-gray-800">
                    <span className="text-gray-400 mr-2">[{l.stage}]</span>
                    {l.line}
                  </div>
                ))
              )}
            </div>
          )}

          {tab === "snapshots" && (
            <div className="space-y-5 text-xs">
              {!build.manifest ? (
                <div className="border border-gray-200 rounded-md p-4 bg-gray-50 text-gray-500">
                  Manifest and snapshot details will appear once environment preparation completes.
                </div>
              ) : (
                <>
                  {/* Snapshot & Cache Summary */}
                  <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                    <InfoTile
                      label="Base Repo Snapshot ID"
                      value={build.manifest.base_repo_snapshot_id || "—"}
                      badge={
                        build.manifest.base_cache_hit ? (
                          <CachePill hit label="BASE HIT" />
                        ) : (
                          <CachePill hit={false} label="BASE BUILT" />
                        )
                      }
                      onCopy={
                        build.manifest.base_repo_snapshot_id
                          ? () => copyText(build.manifest!.base_repo_snapshot_id!)
                          : undefined
                      }
                    />
                    <InfoTile
                      label="Buildroot Repo Snapshot ID"
                      value={build.manifest.repo_snapshot_id || "—"}
                      badge={
                        build.manifest.env_cache_hit ? (
                          <CachePill hit label="ENV HIT" />
                        ) : (
                          <CachePill hit={false} label="ENV BUILT" />
                        )
                      }
                      onCopy={
                        build.manifest.repo_snapshot_id
                          ? () => copyText(build.manifest!.repo_snapshot_id)
                          : undefined
                      }
                    />
                    <InfoTile
                      label="Base Env Key"
                      value={build.manifest.base_env_key}
                      onCopy={() => copyText(build.manifest!.base_env_key)}
                    />
                    <InfoTile
                      label="Buildroot Env Key"
                      value={build.manifest.env_key}
                      onCopy={() => copyText(build.manifest!.env_key)}
                    />
                    <InfoTile
                      label="Buildroot Mode & Isolation"
                      value={`${build.manifest.buildroot_mode} · ${
                        build.manifest.network_isolated ? "offline (--network=none)" : "networked"
                      }`}
                    />
                    <InfoTile
                      label="Compile Cache & Built At"
                      value={`${build.manifest.compile_cache_mode ?? "strict"} · ${formatTimestamp(
                        build.manifest.built_at
                      )}`}
                    />
                  </div>

                  {/* OCI Image Info */}
                  <div className="border border-gray-200 rounded-md p-3.5 space-y-1.5 bg-gray-50">
                    <div className="text-[11px] font-medium text-gray-500 uppercase">
                      Buildroot OCI Reference
                    </div>
                    <div className="font-mono text-xs text-gray-900 break-all">
                      {build.manifest.env_image_ref}
                    </div>
                    {build.manifest.env_image_digest && (
                      <div className="font-mono text-[11px] text-gray-500 break-all">
                        digest: {build.manifest.env_image_digest}
                      </div>
                    )}
                    {(build.manifest.base_image_size_bytes ||
                      build.manifest.env_image_size_bytes) && (
                      <div className="font-mono text-[11px] text-gray-500">
                        {build.manifest.base_image_size_bytes
                          ? `base: ${formatBytes(build.manifest.base_image_size_bytes)}`
                          : ""}
                        {build.manifest.base_image_size_bytes && build.manifest.env_image_size_bytes
                          ? " · "
                          : ""}
                        {build.manifest.env_image_size_bytes
                          ? `buildroot: ${formatBytes(build.manifest.env_image_size_bytes)}`
                          : ""}
                      </div>
                    )}
                  </div>

                  {/* Stage 1 Injected Internal Repos */}
                  <div className="border border-gray-200 rounded-md overflow-hidden">
                    <div className="px-4 py-2.5 bg-gray-50 border-b border-gray-200 flex items-center justify-between">
                      <span className="font-semibold text-gray-800">
                        Stage 1 Injected Internal Repos ({internalRepos.length})
                      </span>
                      <span className="text-[11px] text-gray-500">Tag inheritance chain</span>
                    </div>
                    {internalRepos.length === 0 ? (
                      <div className="p-4 text-gray-500">
                        No internal tag repositories were injected into Stage 1 for this build.
                      </div>
                    ) : (
                      <div className="divide-y divide-gray-200">
                        {internalRepos.map((repo) => (
                          <div key={`${repo.tag}-${repo.url}`} className="p-3.5 space-y-1.5">
                            <div className="flex flex-wrap items-center justify-between gap-2">
                              <div className="flex items-center gap-2">
                                <span className="font-mono font-semibold text-gray-900">
                                  {repo.tag}
                                </span>
                                <span className="font-mono text-[10px] px-1.5 py-0.5 rounded bg-blue-50 text-blue-700 border border-blue-200">
                                  priority {repo.priority}
                                </span>
                              </div>
                              <button
                                type="button"
                                onClick={() => copyText(repo.index_digest)}
                                title={repo.index_digest}
                                className="inline-flex items-center gap-1 font-mono text-[11px] text-gray-500 hover:text-gray-900"
                              >
                                {formatShortHash(repo.index_digest, 20)}
                                <Copy className="w-3 h-3" />
                              </button>
                            </div>
                            <div className="font-mono text-[11px] text-gray-600 break-all">
                              url: {repo.url}
                            </div>
                            {repo.public_key_url && (
                              <div className="font-mono text-[11px] text-gray-500 break-all">
                                key: {repo.public_key_url}
                              </div>
                            )}
                          </div>
                        ))}
                      </div>
                    )}
                  </div>

                  {/* Resolved Build Deps */}
                  {build.manifest.resolved_build_deps.length > 0 && (
                    <div className="border border-gray-200 rounded-md p-3.5 space-y-2">
                      <div className="font-semibold text-gray-800">
                        Resolved Build Dependencies ({build.manifest.resolved_build_deps.length})
                      </div>
                      <div className="flex flex-wrap gap-1.5">
                        {build.manifest.resolved_build_deps.map((dep) => (
                          <span
                            key={dep}
                            className="font-mono text-[11px] px-2 py-0.5 rounded bg-gray-50 border border-gray-200 text-gray-700"
                          >
                            {dep}
                          </span>
                        ))}
                      </div>
                    </div>
                  )}

                  {/* Raw Manifest JSON toggle */}
                  <div className="border border-gray-200 rounded-md overflow-hidden">
                    <button
                      type="button"
                      onClick={() => setShowRawManifest((v) => !v)}
                      className="w-full px-4 py-2.5 bg-gray-50 text-left flex items-center justify-between font-medium text-gray-700 hover:bg-gray-100"
                    >
                      <span>Raw Build Manifest JSON</span>
                      <span className="font-mono text-[11px] text-blue-600">
                        {showRawManifest ? "Hide" : "Expand"}
                      </span>
                    </button>
                    {showRawManifest && (
                      <pre className="p-4 font-mono text-[11px] overflow-x-auto text-gray-800 border-t border-gray-200 bg-white">
                        {JSON.stringify(build.manifest, null, 2)}
                      </pre>
                    )}
                  </div>
                </>
              )}
            </div>
          )}

          {tab === "packages" && (
            <div className="space-y-4">
              {basePackages.length > 0 && (
                <div className="flex flex-wrap items-center gap-2">
                  <button
                    type="button"
                    onClick={() => setPkgLayer("buildroot")}
                    className={`px-3 py-1.5 text-xs rounded-md border ${
                      pkgLayer === "buildroot"
                        ? "border-blue-200 bg-blue-50 text-blue-700 font-medium"
                        : "border-gray-200 text-gray-600 hover:bg-gray-50"
                    }`}
                  >
                    Buildroot Layer ({buildrootPackages.length})
                  </button>
                  <button
                    type="button"
                    onClick={() => setPkgLayer("base")}
                    className={`px-3 py-1.5 text-xs rounded-md border ${
                      pkgLayer === "base"
                        ? "border-blue-200 bg-blue-50 text-blue-700 font-medium"
                        : "border-gray-200 text-gray-600 hover:bg-gray-50"
                    }`}
                  >
                    Base Layer ({basePackages.length})
                  </button>
                </div>
              )}
              <InstalledPackagesPanel
                packages={activePackages}
                loading={loadingFallbackPkgs && pkgLayer === "buildroot"}
                emptyMessage="No installed packages captured for this build yet."
                onNotify={onNotify}
                onLookupImpact={(pkgName, version) => {
                  onClose();
                  onLookupImpact(pkgName, version);
                }}
              />
            </div>
          )}

          {tab === "artifacts" && (
            <div className="space-y-4">
              {build.state === "succeeded" && build.tags.length > 0 && (
                <div className="border border-gray-200 rounded-md p-3.5 bg-gray-50 space-y-2 text-xs">
                  <div className="text-[11px] font-semibold uppercase tracking-wide text-gray-500">
                    Published Tag Repositories
                  </div>
                  <div className="space-y-1.5">
                    {build.tags.map((tg) => {
                      const repoPath = buildTagRepoPath(build.distro_profile_id, tg);
                      const fullRepoUrl = toAbsoluteUrl(repoPath);
                      return (
                        <div
                          key={tg}
                          className="flex flex-col sm:flex-row sm:items-center justify-between gap-2"
                        >
                          <div className="min-w-0 flex flex-wrap items-center gap-2">
                            <span className="font-mono text-[11px] px-1.5 py-0.5 rounded bg-white border border-gray-200 text-gray-800">
                              {tg}
                            </span>
                            <a
                              href={repoPath}
                              target="_blank"
                              rel="noreferrer"
                              className="font-mono text-[11px] text-blue-600 hover:text-blue-700 hover:underline break-all inline-flex items-center gap-1"
                            >
                              <span>{fullRepoUrl}</span>
                              <ExternalLink className="w-3 h-3 shrink-0" />
                            </a>
                          </div>
                          <button
                            type="button"
                            onClick={() => copyText(fullRepoUrl)}
                            className="inline-flex items-center gap-1 self-start sm:self-auto shrink-0 px-2 py-1 rounded border border-gray-200 bg-white text-[11px] font-medium text-gray-700 hover:bg-gray-50"
                          >
                            <Copy className="w-3 h-3" />
                            Copy Repo URL
                          </button>
                        </div>
                      );
                    })}
                  </div>
                </div>
              )}

              <div className="border border-gray-200 rounded-md divide-y divide-gray-200">
                {build.artifacts.length === 0 ? (
                  <div className="p-4 text-xs text-gray-500">No artifacts uploaded yet.</div>
                ) : (
                  build.artifacts.map((a) => {
                    const fullUrl = toAbsoluteUrl(a.download_url);
                    return (
                      <div
                        key={a.filename}
                        className="p-3.5 flex flex-col sm:flex-row sm:items-center justify-between gap-2.5 text-xs"
                      >
                        <div className="min-w-0 space-y-1">
                          <div className="font-mono font-medium text-gray-900 break-all">
                            {a.filename}
                            {a.kind && (
                              <span className="ml-2 font-sans text-[10px] px-1.5 py-0.5 rounded bg-gray-100 text-gray-600">
                                {a.kind}
                              </span>
                            )}
                            {a.signed && (
                              <span className="ml-2 font-sans text-[10px] px-1.5 py-0.5 rounded bg-emerald-50 text-emerald-700 border border-emerald-200">
                                signed
                              </span>
                            )}
                          </div>
                          <div className="font-mono text-[11px] text-gray-500 break-all">
                            {a.arch} · {formatBytes(a.size_bytes)} · sha256:{a.sha256.slice(0, 16)}
                          </div>
                          <div className="font-mono text-[11px] break-all">
                            <a
                              href={a.download_url}
                              className="text-blue-600 hover:text-blue-700 hover:underline"
                            >
                              {fullUrl}
                            </a>
                          </div>
                        </div>
                        <div className="flex items-center gap-2 shrink-0">
                          <button
                            type="button"
                            onClick={() => copyText(fullUrl)}
                            className="inline-flex items-center gap-1 px-2.5 py-1 rounded border border-gray-200 bg-white text-gray-700 hover:bg-gray-50 font-medium"
                          >
                            <Copy className="w-3 h-3" />
                            Copy URL
                          </button>
                          <a
                            href={a.download_url}
                            download={a.filename}
                            className="px-2.5 py-1 rounded bg-blue-600 text-white hover:bg-blue-700 font-medium"
                          >
                            Download
                          </a>
                        </div>
                      </div>
                    );
                  })
                )}
              </div>
            </div>
          )}

          {tab === "supply_chain" && (
            <div className="space-y-4 text-xs">
              <div className="border border-gray-200 rounded-md p-4 space-y-2.5">
                <div className="font-semibold text-gray-800">Supply Chain Attestations</div>
                <div className="flex flex-wrap gap-2">
                  <a
                    href={`/api/v1/builds/${encodeURIComponent(build.id)}/sbom?format=spdx`}
                    target="_blank"
                    rel="noreferrer"
                    className="px-3 py-1.5 rounded-md border border-gray-200 hover:bg-gray-50 text-blue-600 font-medium"
                  >
                    SPDX 2.3 SBOM
                  </a>
                  <a
                    href={`/api/v1/builds/${encodeURIComponent(build.id)}/sbom?format=cyclonedx`}
                    target="_blank"
                    rel="noreferrer"
                    className="px-3 py-1.5 rounded-md border border-gray-200 hover:bg-gray-50 text-blue-600 font-medium"
                  >
                    CycloneDX 1.5 SBOM
                  </a>
                  <a
                    href={`/api/v1/builds/${encodeURIComponent(build.id)}/provenance`}
                    target="_blank"
                    rel="noreferrer"
                    className="px-3 py-1.5 rounded-md border border-gray-200 hover:bg-gray-50 text-blue-600 font-medium"
                  >
                    SLSA v1.0 Provenance
                  </a>
                </div>
              </div>

              <div className="border border-gray-200 rounded-md p-4 space-y-2.5">
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <span className="font-semibold text-gray-800">Reproducibility Verification</span>
                  <button
                    type="button"
                    onClick={async () => {
                      try {
                        await api.verifyRepro(build.id);
                        onNotify("Scheduled verification rebuild");
                        onRefresh();
                      } catch (err) {
                        onNotify((err as Error).message);
                      }
                    }}
                    className="px-2.5 py-1.5 rounded-md bg-blue-600 text-white font-medium hover:bg-blue-700"
                  >
                    Verify Reproducibility
                  </button>
                </div>
                {repros.length === 0 ? (
                  <div className="text-gray-500">No verification reports yet.</div>
                ) : (
                  repros.map((r) => (
                    <div
                      key={r.id}
                      className="bg-gray-50 border border-gray-200 rounded p-2.5 font-mono"
                    >
                      <div className={r.reproducible ? "text-emerald-700" : "text-rose-700"}>
                        {r.summary}
                      </div>
                      {r.diffoscope_output && (
                        <pre className="mt-2 text-[10px] overflow-x-auto">
                          {r.diffoscope_output}
                        </pre>
                      )}
                    </div>
                  ))
                )}
              </div>

              {diag && (
                <div className="border border-gray-200 rounded-md p-4 space-y-2">
                  <div className="font-semibold text-gray-800">Diagnostics & Dep Diff</div>
                  {diag.last_good_nvr && (
                    <div className="text-gray-600">
                      Compared vs last good:{" "}
                      <span className="font-mono break-all">{diag.last_good_nvr}</span>
                    </div>
                  )}
                  {(diag.deps_added.length > 0 || diag.deps_removed.length > 0) && (
                    <div className="font-mono text-[11px] bg-gray-50 p-2 rounded border border-gray-200 break-words">
                      {diag.deps_added.length > 0 && (
                        <div className="text-emerald-700">+ {diag.deps_added.join(", ")}</div>
                      )}
                      {diag.deps_removed.length > 0 && (
                        <div className="text-rose-700">- {diag.deps_removed.join(", ")}</div>
                      )}
                    </div>
                  )}
                  {diag.detected_issues.map((iss, i) => (
                    <div
                      key={i}
                      className="text-amber-700 bg-amber-50 border border-amber-200 rounded p-2"
                    >
                      {iss}
                    </div>
                  ))}
                </div>
              )}
            </div>
          )}

          {tab === "dockerfiles" && (
            <div className="space-y-4">
              <div>
                <div className="text-xs font-semibold text-gray-700 mb-1">
                  Base Image Dockerfile
                </div>
                <pre className="bg-gray-50 border border-gray-200 rounded-md p-3 font-mono text-[11px] overflow-x-auto">
                  {build.base_dockerfile ?? "Not rendered yet"}
                </pre>
              </div>
              <div>
                <div className="text-xs font-semibold text-gray-700 mb-1">
                  Buildroot Image Dockerfile (Stage 1)
                </div>
                <pre className="bg-gray-50 border border-gray-200 rounded-md p-3 font-mono text-[11px] overflow-x-auto">
                  {build.buildroot_dockerfile ?? "Not rendered yet"}
                </pre>
              </div>
            </div>
          )}
        </div>
      </div>
    </div>
  );
}

function InfoTile({
  label,
  value,
  badge,
  onCopy,
}: {
  label: string;
  value: string;
  badge?: React.ReactNode;
  onCopy?: () => void;
}) {
  return (
    <div className="border border-gray-200 rounded-md p-3 bg-white space-y-1 min-w-0">
      <div className="flex items-center justify-between gap-2">
        <span className="text-[11px] font-medium text-gray-500">{label}</span>
        {badge}
      </div>
      <div className="flex items-center justify-between gap-2 min-w-0">
        <span className="font-mono text-xs text-gray-900 truncate" title={value}>
          {value}
        </span>
        {onCopy && (
          <button
            type="button"
            onClick={onCopy}
            className="text-gray-400 hover:text-gray-700 shrink-0"
            title="Copy value"
          >
            <Copy className="w-3.5 h-3.5" />
          </button>
        )}
      </div>
    </div>
  );
}

function CachePill({ hit, label }: { hit: boolean; label: string }) {
  return (
    <span
      className={`font-mono text-[10px] px-1.5 py-0.5 rounded border ${
        hit
          ? "bg-emerald-50 text-emerald-700 border-emerald-200"
          : "bg-gray-100 text-gray-600 border-gray-200"
      }`}
    >
      {label}
    </span>
  );
}
