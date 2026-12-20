import { Fragment, useMemo, useState } from "react";
import { ChevronDown, ChevronRight, Copy, Pin, RefreshCw, Search, Trash2 } from "lucide-react";
import { api, formatBytes, formatShortHash, formatTimestamp } from "../api";
import { InstalledPackagesPanel } from "../components/InstalledPackagesPanel";
import type {
  DistroProfileDto,
  EnvImagePackagesResponse,
  EnvImageRecord,
  RepoSnapshotRecord,
  TagRecord,
} from "../types";

export function EnvCacheView({
  envs,
  snapshots,
  profiles,
  tags,
  onRefresh,
  onNotify,
  onLookupImpact,
}: {
  envs: EnvImageRecord[];
  snapshots: RepoSnapshotRecord[];
  profiles: DistroProfileDto[];
  tags: TagRecord[];
  onRefresh: () => void;
  onNotify: (m: string) => void;
  onLookupImpact: (pkgName: string, version?: string) => void;
}) {
  // Snapshot filters & refresh state
  const [snapDistro, setSnapDistro] = useState("");
  const [snapArch, setSnapArch] = useState("");
  const [snapTag, setSnapTag] = useState("");
  const [forcePinned, setForcePinned] = useState(false);
  const [refreshingSnaps, setRefreshingSnaps] = useState(false);
  const [expandedSnapId, setExpandedSnapId] = useState<string | null>(null);

  // Env image filters & expanded packages state
  const [envDistro, setEnvDistro] = useState("");
  const [envLayer, setEnvLayer] = useState<"" | "base" | "buildroot">("");
  const [envQuery, setEnvQuery] = useState("");
  const [expandedEnvKey, setExpandedEnvKey] = useState<string | null>(null);
  const [envPkgCache, setEnvPkgCache] = useState<Record<string, EnvImagePackagesResponse>>({});
  const [loadingEnvKey, setLoadingEnvKey] = useState<string | null>(null);

  // Dynamically derive distros, arches, and tags from backend data
  const allDistros = useMemo(() => {
    const set = new Set<string>();
    for (const p of profiles) set.add(p.id);
    for (const s of snapshots) set.add(s.distro_profile_id);
    for (const e of envs) set.add(e.distro_profile_id);
    return Array.from(set).sort();
  }, [profiles, snapshots, envs]);

  const allArches = useMemo(() => {
    const set = new Set<string>();
    for (const p of profiles) {
      if (!snapDistro || p.id === snapDistro) {
        for (const a of p.arches) set.add(a);
      }
    }
    for (const s of snapshots) {
      if (!snapDistro || s.distro_profile_id === snapDistro) set.add(s.arch);
    }
    for (const e of envs) {
      if (!snapDistro || e.distro_profile_id === snapDistro) set.add(e.arch);
    }
    return Array.from(set).sort();
  }, [profiles, snapshots, envs, snapDistro]);

  const allSnapTags = useMemo(() => {
    const set = new Set<string>();
    for (const t of tags) {
      if (!snapDistro || t.distro_profile_id === snapDistro) set.add(t.name);
    }
    for (const s of snapshots) {
      if (!snapDistro || s.distro_profile_id === snapDistro) set.add(s.tag_name);
    }
    return Array.from(set).sort();
  }, [tags, snapshots, snapDistro]);

  const filteredSnapshots = useMemo(() => {
    return snapshots.filter((s) => {
      if (snapDistro && s.distro_profile_id !== snapDistro) return false;
      if (snapArch && s.arch !== snapArch) return false;
      if (snapTag && s.tag_name !== snapTag) return false;
      return true;
    });
  }, [snapshots, snapDistro, snapArch, snapTag]);

  const filteredEnvs = useMemo(() => {
    const q = envQuery.trim().toLowerCase();
    return envs.filter((e) => {
      if (envDistro && e.distro_profile_id !== envDistro) return false;
      if (envLayer && e.layer_kind !== envLayer) return false;
      if (q) {
        const hay = [
          e.env_key,
          e.parent_env_key ?? "",
          e.repo_snapshot_id ?? "",
          e.distro_profile_id,
          e.arch,
          e.oci_ref,
        ]
          .join(" ")
          .toLowerCase();
        if (!hay.includes(q)) return false;
      }
      return true;
    });
  }, [envs, envDistro, envLayer, envQuery]);

  const copyText = async (val: string) => {
    try {
      await navigator.clipboard.writeText(val);
      onNotify("Copied to clipboard");
    } catch {
      onNotify("Clipboard unavailable");
    }
  };

  const handleRefreshSnapshots = async () => {
    setRefreshingSnaps(true);
    try {
      const res = await api.refreshRepoSnapshots({
        distro_profile_id: snapDistro || null,
        arch: snapArch || null,
        tag_name: snapTag || null,
        force_pinned: forcePinned,
      });
      onNotify(
        `Probed ${res.refreshed} repository snapshot${res.refreshed === 1 ? "" : "s"} (lazy metadata only)`
      );
      onRefresh();
    } catch (e) {
      onNotify((e as Error).message);
    } finally {
      setRefreshingSnaps(false);
    }
  };

  const toggleExpandEnv = async (env: EnvImageRecord) => {
    if (expandedEnvKey === env.env_key) {
      setExpandedEnvKey(null);
      return;
    }
    setExpandedEnvKey(env.env_key);
    setLoadingEnvKey(env.env_key);
    try {
      const res = await api.envImagePackages(env.env_key);
      setEnvPkgCache((prev) => ({ ...prev, [env.env_key]: res }));
    } catch (e) {
      onNotify((e as Error).message);
    } finally {
      setLoadingEnvKey(null);
    }
  };

  const runGc = async (dry: boolean) => {
    try {
      const res = await api.gcEnv(dry);
      onNotify(
        dry
          ? `GC dry-run: ${res.reclaimable_count} reclaimable`
          : `GC removed ${res.reclaimable_count} unused images`
      );
      onRefresh();
    } catch (e) {
      onNotify((e as Error).message);
    }
  };

  return (
    <div className="space-y-6">
      {/* Repository Snapshots Section */}
      <section className="border border-gray-200 rounded-lg bg-white overflow-hidden">
        <div className="px-4 sm:px-5 py-3.5 border-b border-gray-200 flex flex-col lg:flex-row lg:items-center lg:justify-between gap-3">
          <div>
            <h2 className="text-sm font-semibold text-gray-900">
              Repository Metadata Snapshots ({filteredSnapshots.length})
            </h2>
            <p className="text-xs text-gray-500 mt-0.5">
              Lazy external (immutable/mutable) and internal tag repository digests — refreshing
              never triggers eager base builds.
            </p>
          </div>
          <div className="flex flex-wrap items-center gap-2">
            <label className="inline-flex items-center gap-1.5 text-xs text-gray-600 px-2 py-1 border border-gray-200 rounded-md bg-gray-50">
              <input
                type="checkbox"
                checked={forcePinned}
                onChange={(e) => setForcePinned(e.target.checked)}
              />
              Force pinned
            </label>
            <button
              type="button"
              disabled={refreshingSnaps}
              onClick={handleRefreshSnapshots}
              className="inline-flex items-center gap-1.5 px-3 py-1.5 text-xs font-medium rounded-md bg-blue-600 text-white hover:bg-blue-700 disabled:opacity-60"
            >
              <RefreshCw className={`w-3.5 h-3.5 ${refreshingSnaps ? "animate-spin" : ""}`} />
              {refreshingSnaps ? "Probing..." : "Refresh Snapshots"}
            </button>
          </div>
        </div>

        {/* Snapshot filter bar */}
        <div className="px-4 sm:px-5 py-3 bg-gray-50 border-b border-gray-200 grid grid-cols-1 sm:grid-cols-3 gap-2">
          <select
            value={snapDistro}
            onChange={(e) => {
              setSnapDistro(e.target.value);
              setSnapArch("");
              setSnapTag("");
            }}
            className="border border-gray-200 rounded-md px-2.5 py-1.5 text-xs bg-white font-mono"
          >
            <option value="">All distros</option>
            {allDistros.map((d) => (
              <option key={d} value={d}>
                {d}
              </option>
            ))}
          </select>
          <select
            value={snapArch}
            onChange={(e) => setSnapArch(e.target.value)}
            className="border border-gray-200 rounded-md px-2.5 py-1.5 text-xs bg-white font-mono"
          >
            <option value="">All arches</option>
            {allArches.map((a) => (
              <option key={a} value={a}>
                {a}
              </option>
            ))}
          </select>
          <select
            value={snapTag}
            onChange={(e) => setSnapTag(e.target.value)}
            className="border border-gray-200 rounded-md px-2.5 py-1.5 text-xs bg-white font-mono"
          >
            <option value="">All tags</option>
            {allSnapTags.map((t) => (
              <option key={t} value={t}>
                {t}
              </option>
            ))}
          </select>
        </div>

        {/* Snapshot list */}
        <div className="divide-y divide-gray-200">
          {filteredSnapshots.length === 0 ? (
            <div className="p-5 text-xs text-gray-500">
              No repository snapshots recorded yet. Click{" "}
              <span className="font-medium text-gray-700">Refresh Snapshots</span> to probe enabled
              upstream and internal repositories.
            </div>
          ) : (
            filteredSnapshots.map((snap) => {
              const isOpen = expandedSnapId === snap.id;
              return (
                <div key={snap.id} className="bg-white">
                  <button
                    type="button"
                    onClick={() => setExpandedSnapId(isOpen ? null : snap.id)}
                    className="w-full text-left px-4 sm:px-5 py-3.5 hover:bg-gray-50 flex flex-col sm:flex-row sm:items-center justify-between gap-2"
                  >
                    <div className="flex items-start gap-2 min-w-0">
                      <span className="mt-0.5 text-gray-400 shrink-0">
                        {isOpen ? (
                          <ChevronDown className="w-4 h-4" />
                        ) : (
                          <ChevronRight className="w-4 h-4" />
                        )}
                      </span>
                      <div className="min-w-0 space-y-1">
                        <div className="flex flex-wrap items-center gap-2">
                          <span className="font-mono text-xs font-semibold text-gray-900 break-all">
                            {snap.id}
                          </span>
                          <span className="font-mono text-[11px] px-1.5 py-0.5 rounded bg-gray-100 text-gray-700">
                            {snap.distro_profile_id} / {snap.arch}
                          </span>
                          <span className="font-mono text-[11px] px-1.5 py-0.5 rounded bg-blue-50 text-blue-700 border border-blue-200">
                            {snap.tag_name}
                          </span>
                        </div>
                        <div className="font-mono text-[11px] text-gray-500 flex flex-wrap items-center gap-x-3 gap-y-0.5">
                          <span>base: {snap.base_snapshot_id}</span>
                          <span>
                            {snap.external_repos.length} external · {snap.internal_repos.length}{" "}
                            internal
                          </span>
                        </div>
                      </div>
                    </div>
                    <div className="text-[11px] text-gray-400 font-mono pl-6 sm:pl-0 shrink-0">
                      {formatTimestamp(snap.created_at)}
                    </div>
                  </button>

                  {isOpen && (
                    <div className="px-4 sm:px-5 pb-4 pt-1 bg-gray-50/70 border-t border-gray-100 space-y-4 text-xs">
                      {/* External repos */}
                      <div className="space-y-2">
                        <div className="text-[11px] font-semibold uppercase tracking-wide text-gray-500">
                          External Repositories ({snap.external_repos.length})
                        </div>
                        {snap.external_repos.length === 0 ? (
                          <div className="text-gray-500">None</div>
                        ) : (
                          <div className="grid grid-cols-1 lg:grid-cols-2 gap-2.5">
                            {snap.external_repos.map((ext) => (
                              <div
                                key={`${ext.name}-${ext.url}`}
                                className="border border-gray-200 rounded-md p-3 bg-white space-y-1.5 min-w-0"
                              >
                                <div className="flex flex-wrap items-center justify-between gap-2">
                                  <span className="font-mono font-semibold text-gray-900">
                                    {ext.name}
                                  </span>
                                  <div className="flex items-center gap-1.5">
                                    <span
                                      className={`font-mono text-[10px] px-1.5 py-0.5 rounded border ${
                                        ext.mutability === "immutable"
                                          ? "bg-emerald-50 text-emerald-700 border-emerald-200"
                                          : "bg-amber-50 text-amber-700 border-amber-200"
                                      }`}
                                    >
                                      {ext.mutability}
                                    </span>
                                    <span className="font-mono text-[10px] px-1.5 py-0.5 rounded bg-gray-100 text-gray-600 border border-gray-200">
                                      {ext.sync_policy}
                                    </span>
                                  </div>
                                </div>
                                <div className="font-mono text-[11px] text-gray-500 break-all">
                                  {ext.url}
                                </div>
                                <div className="flex flex-wrap items-center justify-between gap-2 pt-0.5">
                                  <button
                                    type="button"
                                    onClick={() => copyText(ext.metadata_sha256)}
                                    title={ext.metadata_sha256}
                                    className="inline-flex items-center gap-1 font-mono text-[11px] text-gray-700 hover:text-blue-600"
                                  >
                                    <span>sha256: {formatShortHash(ext.metadata_sha256, 16)}</span>
                                    <Copy className="w-3 h-3" />
                                  </button>
                                  <span className="text-[11px] text-gray-400">
                                    {formatTimestamp(ext.checked_at)}
                                  </span>
                                </div>
                              </div>
                            ))}
                          </div>
                        )}
                      </div>

                      {/* Internal repos */}
                      <div className="space-y-2">
                        <div className="text-[11px] font-semibold uppercase tracking-wide text-gray-500">
                          Internal Tag Repositories ({snap.internal_repos.length})
                        </div>
                        {snap.internal_repos.length === 0 ? (
                          <div className="text-gray-500">
                            No published internal tag indexes in this tag inheritance chain.
                          </div>
                        ) : (
                          <div className="grid grid-cols-1 lg:grid-cols-2 gap-2.5">
                            {snap.internal_repos.map((ir) => (
                              <div
                                key={`${ir.tag}-${ir.url}`}
                                className="border border-blue-100 rounded-md p-3 bg-white space-y-1.5 min-w-0"
                              >
                                <div className="flex flex-wrap items-center justify-between gap-2">
                                  <span className="font-mono font-semibold text-gray-900">
                                    {ir.tag}
                                  </span>
                                  <span className="font-mono text-[10px] px-1.5 py-0.5 rounded bg-blue-50 text-blue-700 border border-blue-200">
                                    priority {ir.priority}
                                  </span>
                                </div>
                                <div className="font-mono text-[11px] text-gray-600 break-all">
                                  {ir.url}
                                </div>
                                {ir.public_key_url && (
                                  <div className="font-mono text-[11px] text-gray-500 break-all">
                                    key: {ir.public_key_url}
                                  </div>
                                )}
                                <button
                                  type="button"
                                  onClick={() => copyText(ir.index_digest)}
                                  title={ir.index_digest}
                                  className="inline-flex items-center gap-1 font-mono text-[11px] text-gray-700 hover:text-blue-600"
                                >
                                  <span>{formatShortHash(ir.index_digest, 22)}</span>
                                  <Copy className="w-3 h-3" />
                                </button>
                              </div>
                            ))}
                          </div>
                        )}
                      </div>
                    </div>
                  )}
                </div>
              );
            })
          )}
        </div>
      </section>

      {/* Cached Env Images Section */}
      <section className="space-y-3">
        <div className="flex flex-col sm:flex-row sm:items-center justify-between gap-3">
          <div>
            <h2 className="text-sm font-semibold text-gray-900">
              Cached Environment Images ({filteredEnvs.length})
            </h2>
            <p className="text-xs text-gray-500">
              Click any cached image to inspect its captured installed package inventory.
            </p>
          </div>
          <div className="flex flex-wrap items-center gap-2">
            <button
              type="button"
              onClick={async () => {
                try {
                  const res = await api.warmEnv({
                    distro_profile_id: envDistro || null,
                  });
                  onNotify(`Pre-warmed ${res.warmed.length} base images`);
                  onRefresh();
                } catch (e) {
                  onNotify((e as Error).message);
                }
              }}
              className="px-3 py-1.5 text-xs font-medium border border-blue-200 bg-blue-50 text-blue-700 rounded-md hover:bg-blue-100"
            >
              Pre-warm Base
            </button>
            <button
              type="button"
              onClick={() => runGc(true)}
              className="px-3 py-1.5 text-xs border border-gray-200 rounded-md hover:bg-gray-50 bg-white"
            >
              GC Dry-Run
            </button>
            <button
              type="button"
              onClick={() => runGc(false)}
              className="inline-flex items-center gap-1 px-3 py-1.5 text-xs border border-gray-200 rounded-md hover:bg-gray-50 bg-white text-rose-600"
            >
              <Trash2 className="w-3.5 h-3.5" />
              Run GC
            </button>
          </div>
        </div>

        {/* Env filter bar */}
        <div className="grid grid-cols-1 sm:grid-cols-4 gap-2">
          <div className="relative sm:col-span-2">
            <Search className="w-3.5 h-3.5 text-gray-400 absolute left-2.5 top-1/2 -translate-y-1/2 pointer-events-none" />
            <input
              value={envQuery}
              onChange={(e) => setEnvQuery(e.target.value)}
              placeholder="Search env_key, snapshot ID, OCI ref..."
              className="w-full pl-8 pr-3 py-1.5 text-xs border border-gray-200 rounded-md bg-white"
            />
          </div>
          <select
            value={envDistro}
            onChange={(e) => setEnvDistro(e.target.value)}
            className="border border-gray-200 rounded-md px-2.5 py-1.5 text-xs bg-white font-mono"
          >
            <option value="">All distros</option>
            {allDistros.map((d) => (
              <option key={d} value={d}>
                {d}
              </option>
            ))}
          </select>
          <select
            value={envLayer}
            onChange={(e) => setEnvLayer(e.target.value as "" | "base" | "buildroot")}
            className="border border-gray-200 rounded-md px-2.5 py-1.5 text-xs bg-white font-mono"
          >
            <option value="">All layers</option>
            <option value="base">base</option>
            <option value="buildroot">buildroot</option>
          </select>
        </div>

        <div className="border border-gray-200 rounded-lg overflow-hidden bg-white">
          {filteredEnvs.length === 0 ? (
            <div className="p-5 text-xs text-gray-500">No cached environment images match.</div>
          ) : (
            <>
              {/* Mobile cards */}
              <div className="md:hidden divide-y divide-gray-200">
                {filteredEnvs.map((e) => {
                  const isOpen = expandedEnvKey === e.env_key;
                  const loaded = envPkgCache[e.env_key];
                  const pkgCount = loaded?.count ?? e.installed_packages?.length;
                  return (
                    <div key={e.env_key} className="p-4 space-y-2.5">
                      <div className="flex items-start justify-between gap-2">
                        <button
                          type="button"
                          onClick={() => toggleExpandEnv(e)}
                          className="flex items-start gap-2 text-left min-w-0 flex-1"
                        >
                          <span className="mt-0.5 text-gray-400 shrink-0">
                            {isOpen ? (
                              <ChevronDown className="w-4 h-4" />
                            ) : (
                              <ChevronRight className="w-4 h-4" />
                            )}
                          </span>
                          <div className="min-w-0 space-y-1">
                            <div className="flex flex-wrap items-center gap-1.5">
                              <span className="text-[10px] font-mono px-1.5 py-0.5 rounded bg-gray-100 text-gray-700">
                                {e.layer_kind}
                              </span>
                              <span className="font-mono text-xs font-medium text-gray-900">
                                {formatShortHash(e.env_key, 16)}
                              </span>
                            </div>
                            <div className="font-mono text-[11px] text-gray-600">
                              {e.distro_profile_id} / {e.arch} · {e.buildroot_mode}
                            </div>
                            <div className="font-mono text-[11px] text-gray-500 break-all">
                              snap: {e.repo_snapshot_id ?? "—"}
                            </div>
                            <div className="font-mono text-[11px] text-gray-500">
                              hits: {e.hit_count} · {formatBytes(e.size_bytes)}
                              {typeof pkgCount === "number" ? ` · ${pkgCount} pkgs` : ""}
                            </div>
                          </div>
                        </button>
                        <button
                          type="button"
                          onClick={async () => {
                            await api.pinEnv(e.env_key, !e.pinned);
                            onRefresh();
                          }}
                          className={`inline-flex items-center gap-1 text-xs px-2 py-1 rounded border shrink-0 ${
                            e.pinned
                              ? "border-blue-200 bg-blue-50 text-blue-700"
                              : "border-gray-200 text-gray-600 hover:bg-gray-50"
                          }`}
                        >
                          <Pin className="w-3 h-3" />
                          {e.pinned ? "Pinned" : "Pin"}
                        </button>
                      </div>

                      {isOpen && (
                        <div className="pt-2 border-t border-gray-100 space-y-2">
                          <div className="font-mono text-[11px] text-gray-500 break-all">
                            ref: {e.oci_ref}
                          </div>
                          <InstalledPackagesPanel
                            packages={loaded?.installed_packages ?? e.installed_packages ?? []}
                            loading={loadingEnvKey === e.env_key && !loaded}
                            onNotify={onNotify}
                            onLookupImpact={onLookupImpact}
                          />
                        </div>
                      )}
                    </div>
                  );
                })}
              </div>

              {/* Desktop table */}
              <div className="hidden md:block overflow-x-auto">
                <table className="w-full text-sm">
                  <thead className="bg-gray-50 text-gray-500 text-xs uppercase">
                    <tr>
                      <th className="text-left px-4 py-2.5 font-medium">Layer / Env Key</th>
                      <th className="text-left px-4 py-2.5 font-medium">Distro / Arch</th>
                      <th className="text-left px-4 py-2.5 font-medium">Repo Snapshot</th>
                      <th className="text-left px-4 py-2.5 font-medium">Packages</th>
                      <th className="text-left px-4 py-2.5 font-medium">Hits</th>
                      <th className="text-left px-4 py-2.5 font-medium">Size</th>
                      <th className="text-right px-4 py-2.5 font-medium">Pin</th>
                    </tr>
                  </thead>
                  <tbody className="divide-y divide-gray-200">
                    {filteredEnvs.map((e) => {
                      const isOpen = expandedEnvKey === e.env_key;
                      const loaded = envPkgCache[e.env_key];
                      const pkgCount = loaded?.count ?? e.installed_packages?.length;
                      return (
                        <Fragment key={e.env_key}>
                          <tr
                            onClick={() => toggleExpandEnv(e)}
                            className="hover:bg-gray-50 cursor-pointer"
                          >
                            <td className="px-4 py-3">
                              <div className="flex items-center gap-2">
                                <span className="text-gray-400">
                                  {isOpen ? (
                                    <ChevronDown className="w-4 h-4" />
                                  ) : (
                                    <ChevronRight className="w-4 h-4" />
                                  )}
                                </span>
                                <span className="text-[10px] font-mono px-1.5 py-0.5 rounded bg-gray-100 text-gray-700">
                                  {e.layer_kind}
                                </span>
                                <span
                                  className="font-mono text-xs text-gray-900"
                                  title={e.env_key}
                                >
                                  {formatShortHash(e.env_key, 16)}
                                </span>
                              </div>
                            </td>
                            <td className="px-4 py-3 font-mono text-xs text-gray-600">
                              {e.distro_profile_id} / {e.arch}
                              <span className="ml-1.5 text-[10px] text-gray-400">
                                ({e.buildroot_mode})
                              </span>
                            </td>
                            <td
                              className="px-4 py-3 font-mono text-xs text-gray-600"
                              title={e.repo_snapshot_id ?? undefined}
                            >
                              {e.repo_snapshot_id ?? "—"}
                            </td>
                            <td className="px-4 py-3 font-mono text-xs text-blue-600">
                              {typeof pkgCount === "number" ? `${pkgCount} pkgs` : "Inspect"}
                            </td>
                            <td className="px-4 py-3 font-mono text-xs text-gray-700">
                              {e.hit_count}
                            </td>
                            <td className="px-4 py-3 font-mono text-xs text-gray-600">
                              {formatBytes(e.size_bytes)}
                            </td>
                            <td
                              className="px-4 py-3 text-right"
                              onClick={(ev) => ev.stopPropagation()}
                            >
                              <button
                                type="button"
                                onClick={async () => {
                                  await api.pinEnv(e.env_key, !e.pinned);
                                  onRefresh();
                                }}
                                className={`inline-flex items-center gap-1 text-xs px-2 py-1 rounded border ${
                                  e.pinned
                                    ? "border-blue-200 bg-blue-50 text-blue-700"
                                    : "border-gray-200 text-gray-600 hover:bg-gray-50"
                                }`}
                              >
                                <Pin className="w-3 h-3" />
                                {e.pinned ? "Pinned" : "Pin"}
                              </button>
                            </td>
                          </tr>
                          {isOpen && (
                            <tr className="bg-gray-50/60">
                              <td colSpan={7} className="px-5 py-4 space-y-3">
                                <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
                                  <div className="font-mono text-[11px] text-gray-600 break-all">
                                    <span className="text-gray-400">env_key:</span> {e.env_key}
                                    {e.parent_env_key && (
                                      <>
                                        {" · "}
                                        <span className="text-gray-400">parent:</span>{" "}
                                        {formatShortHash(e.parent_env_key, 16)}
                                      </>
                                    )}
                                    {" · "}
                                    <span className="text-gray-400">oci:</span> {e.oci_ref}
                                  </div>
                                  <button
                                    type="button"
                                    onClick={() => copyText(e.env_key)}
                                    className="inline-flex items-center gap-1 text-[11px] text-gray-500 hover:text-gray-900"
                                  >
                                    <Copy className="w-3 h-3" />
                                    Copy key
                                  </button>
                                </div>
                                <InstalledPackagesPanel
                                  packages={
                                    loaded?.installed_packages ?? e.installed_packages ?? []
                                  }
                                  loading={loadingEnvKey === e.env_key && !loaded}
                                  onNotify={onNotify}
                                  onLookupImpact={onLookupImpact}
                                />
                              </td>
                            </tr>
                          )}
                        </Fragment>
                      );
                    })}
                  </tbody>
                </table>
              </div>
            </>
          )}
        </div>
      </section>
    </div>
  );
}
