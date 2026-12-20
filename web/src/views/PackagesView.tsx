import { useEffect, useMemo, useState } from "react";
import { Search } from "lucide-react";
import { api, formatPackageVersion, formatTimestamp } from "../api";
import { SourceBadge } from "../components/InstalledPackagesPanel";
import { StatusBadge } from "../components/StatusBadge";
import type {
  BuildRecord,
  DistroProfileDto,
  ImpactedBuildsResponse,
  PackageSummary,
  TagRecord,
  WorkerRecord,
} from "../types";

export interface ImpactLookupSeed {
  pkgName: string;
  version?: string;
  nonce: number;
}

export function PackagesView({
  packages,
  tags,
  profiles,
  workers,
  builds,
  impactSeed,
  onSelectBuild,
  onRefresh,
  onNotify,
  onBuildPackage,
}: {
  packages: PackageSummary[];
  tags: TagRecord[];
  profiles: DistroProfileDto[];
  workers: WorkerRecord[];
  builds: BuildRecord[];
  impactSeed: ImpactLookupSeed | null;
  onSelectBuild: (b: BuildRecord) => void;
  onRefresh: () => void;
  onNotify: (m: string) => void;
  onBuildPackage: () => void;
}) {
  // Register package form
  const [name, setName] = useState("");
  const [repoUrl, setRepoUrl] = useState("");
  const [defaultRef, setDefaultRef] = useState("main");
  const [description, setDescription] = useState("");
  const [owner, setOwner] = useState("admin");
  const [bindTag, setBindTag] = useState("");

  // Dependency impact reverse-lookup state
  const [impactPkg, setImpactPkg] = useState("");
  const [impactVersion, setImpactVersion] = useState("");
  const [impactRelease, setImpactRelease] = useState("");
  const [impactArch, setImpactArch] = useState("");
  const [impactDistro, setImpactDistro] = useState("");
  const [impactLoading, setImpactLoading] = useState(false);
  const [impactResult, setImpactResult] = useState<ImpactedBuildsResponse | null>(null);

  useEffect(() => {
    if (tags.length > 0 && !tags.some((t) => t.name === bindTag)) {
      setBindTag(tags[0].name);
    }
  }, [tags, bindTag]);

  const availableArches = useMemo(() => {
    const set = new Set<string>();
    for (const p of profiles) {
      for (const a of p.arches) set.add(a);
    }
    for (const w of workers) set.add(w.arch);
    return Array.from(set).sort();
  }, [profiles, workers]);

  const runImpactLookup = async (params: {
    pkg: string;
    version?: string;
    release?: string;
    arch?: string;
    distro?: string;
  }) => {
    const trimmed = params.pkg.trim();
    if (!trimmed) {
      onNotify("Enter a dependency package name to search");
      return;
    }
    setImpactLoading(true);
    try {
      const res = await api.impactedBuilds(trimmed, {
        version: params.version,
        release: params.release,
        arch: params.arch,
        distro: params.distro,
      });
      setImpactResult(res);
    } catch (err) {
      onNotify((err as Error).message);
    } finally {
      setImpactLoading(false);
    }
  };

  useEffect(() => {
    if (!impactSeed || !impactSeed.pkgName) return;
    setImpactPkg(impactSeed.pkgName);
    setImpactVersion(impactSeed.version ?? "");
    setImpactRelease("");
    setImpactArch("");
    setImpactDistro("");
    runImpactLookup({
      pkg: impactSeed.pkgName,
      version: impactSeed.version,
    });
  }, [impactSeed]);

  const handleOpenImpactedBuild = async (buildId: string) => {
    const existing = builds.find((b) => b.id === buildId);
    if (existing) {
      onSelectBuild(existing);
      return;
    }
    try {
      const fetched = await api.build(buildId);
      onSelectBuild(fetched);
    } catch (err) {
      onNotify((err as Error).message);
    }
  };

  const handleCreate = async (e: React.FormEvent) => {
    e.preventDefault();
    try {
      await api.createPackage({
        name,
        description,
        upstream_repo_url: repoUrl,
        default_ref: defaultRef,
        owner: owner || "admin",
      });
      setName("");
      setRepoUrl("");
      setDescription("");
      onNotify("Package registered");
      onRefresh();
    } catch (err) {
      onNotify((err as Error).message);
    }
  };

  return (
    <div className="space-y-6">
      {/* Dependency Impact Reverse Lookup Panel */}
      <section className="border border-gray-200 rounded-lg bg-white overflow-hidden">
        <div className="px-4 sm:px-5 py-3.5 border-b border-gray-200">
          <h2 className="text-sm font-semibold text-gray-900">
            Dependency Impact Reverse Lookup
          </h2>
          <p className="text-xs text-gray-500 mt-0.5">
            Find historical builds whose base or buildroot environment installed a specific
            dependency package (across any distro or package format).
          </p>
        </div>

        <form
          onSubmit={(e) => {
            e.preventDefault();
            runImpactLookup({
              pkg: impactPkg,
              version: impactVersion,
              release: impactRelease,
              arch: impactArch,
              distro: impactDistro,
            });
          }}
          className="p-4 sm:p-5 bg-gray-50/70 border-b border-gray-200 space-y-3"
        >
          <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-6 gap-2.5">
            <div className="lg:col-span-2">
              <label className="block text-[11px] font-medium text-gray-600 mb-1">
                Dependency Package Name *
              </label>
              <input
                value={impactPkg}
                onChange={(e) => setImpactPkg(e.target.value)}
                placeholder="e.g. glibc, openssl-libs, musl"
                className="w-full border border-gray-200 rounded-md px-3 py-1.5 text-xs font-mono bg-white"
                required
              />
            </div>
            <div>
              <label className="block text-[11px] font-medium text-gray-600 mb-1">
                Version (optional)
              </label>
              <input
                value={impactVersion}
                onChange={(e) => setImpactVersion(e.target.value)}
                placeholder="e.g. 2.43"
                className="w-full border border-gray-200 rounded-md px-3 py-1.5 text-xs font-mono bg-white"
              />
            </div>
            <div>
              <label className="block text-[11px] font-medium text-gray-600 mb-1">
                Release (optional)
              </label>
              <input
                value={impactRelease}
                onChange={(e) => setImpactRelease(e.target.value)}
                placeholder="e.g. 10.fc44 or r0"
                className="w-full border border-gray-200 rounded-md px-3 py-1.5 text-xs font-mono bg-white"
              />
            </div>
            <div>
              <label className="block text-[11px] font-medium text-gray-600 mb-1">
                Arch (optional)
              </label>
              <input
                list="impact-arch-options"
                value={impactArch}
                onChange={(e) => setImpactArch(e.target.value)}
                placeholder="any arch"
                className="w-full border border-gray-200 rounded-md px-3 py-1.5 text-xs font-mono bg-white"
              />
              <datalist id="impact-arch-options">
                {availableArches.map((a) => (
                  <option key={a} value={a} />
                ))}
              </datalist>
            </div>
            <div>
              <label className="block text-[11px] font-medium text-gray-600 mb-1">
                Distro (optional)
              </label>
              <select
                value={impactDistro}
                onChange={(e) => setImpactDistro(e.target.value)}
                className="w-full border border-gray-200 rounded-md px-2.5 py-1.5 text-xs font-mono bg-white"
              >
                <option value="">Any distro</option>
                {profiles.map((p) => (
                  <option key={p.id} value={p.id}>
                    {p.id}
                  </option>
                ))}
              </select>
            </div>
          </div>

          <div className="flex flex-wrap items-center gap-2">
            <button
              type="submit"
              disabled={impactLoading}
              className="inline-flex items-center gap-1.5 px-3.5 py-1.5 rounded-md bg-blue-600 text-white text-xs font-medium hover:bg-blue-700 disabled:opacity-60"
            >
              <Search className="w-3.5 h-3.5" />
              {impactLoading ? "Searching..." : "Find Impacted Builds"}
            </button>
            {impactResult && (
              <button
                type="button"
                onClick={() => {
                  setImpactResult(null);
                  setImpactPkg("");
                  setImpactVersion("");
                  setImpactRelease("");
                  setImpactArch("");
                  setImpactDistro("");
                }}
                className="px-2.5 py-1.5 text-xs text-gray-600 border border-gray-200 rounded-md bg-white hover:bg-gray-50"
              >
                Clear
              </button>
            )}
          </div>
        </form>

        {impactResult && (
          <div className="p-4 sm:p-5 space-y-3">
            <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
              <div className="text-gray-700">
                Found <span className="font-mono font-semibold">{impactResult.count}</span>{" "}
                impacted build{impactResult.count === 1 ? "" : "s"} for{" "}
                <span className="font-mono font-semibold text-gray-900">
                  {impactResult.query.package}
                </span>
                {impactResult.query.version && (
                  <span className="font-mono text-gray-600">
                    ={impactResult.query.version}
                    {impactResult.query.release ? `-${impactResult.query.release}` : ""}
                  </span>
                )}
              </div>
            </div>

            {impactResult.impacted_builds.length === 0 ? (
              <div className="text-xs text-gray-500 border border-gray-200 rounded-md p-4 bg-gray-50">
                No historical builds matched this package query.
              </div>
            ) : (
              <div className="border border-gray-200 rounded-md divide-y divide-gray-200">
                {impactResult.impacted_builds.map((item) => (
                  <div
                    key={item.build_id}
                    className="p-3.5 hover:bg-gray-50 flex flex-col sm:flex-row sm:items-start justify-between gap-3 text-xs"
                  >
                    <div className="space-y-1.5 min-w-0">
                      <div className="flex flex-wrap items-center gap-2">
                        <button
                          type="button"
                          onClick={() => handleOpenImpactedBuild(item.build_id)}
                          className="font-mono font-semibold text-blue-600 hover:text-blue-700 break-all text-left"
                        >
                          {item.nvr}
                        </button>
                        <StatusBadge state={item.state} />
                        {item.matched_layers.map((layer) => (
                          <span
                            key={layer}
                            className="font-mono text-[10px] px-1.5 py-0.5 rounded bg-gray-100 text-gray-700"
                          >
                            {layer}
                          </span>
                        ))}
                      </div>
                      <div className="font-mono text-[11px] text-gray-500">
                        {item.distro_profile_id} · {item.target_name} ·{" "}
                        {formatTimestamp(item.created_at)}
                      </div>
                      <div className="flex flex-wrap gap-1.5 pt-0.5">
                        {item.matched_packages.map((mp, idx) => (
                          <span
                            key={`${mp.name}-${mp.version}-${idx}`}
                            className="inline-flex items-center gap-1.5 px-2 py-0.5 rounded bg-gray-50 border border-gray-200 font-mono text-[11px] text-gray-800"
                          >
                            <span>
                              {mp.name}-{formatPackageVersion(mp)}
                              {mp.arch ? `.${mp.arch}` : ""}
                            </span>
                            <SourceBadge source={mp.source} />
                          </span>
                        ))}
                      </div>
                    </div>
                    <button
                      type="button"
                      onClick={() => handleOpenImpactedBuild(item.build_id)}
                      className="shrink-0 self-start text-xs font-medium text-blue-600 hover:text-blue-700"
                    >
                      Inspect build →
                    </button>
                  </div>
                ))}
              </div>
            )}
          </div>
        )}
      </section>

      {/* Registered Packages */}
      <section className="border border-gray-200 rounded-lg overflow-hidden bg-white">
        <div className="px-4 sm:px-5 py-3 border-b border-gray-200 flex items-center justify-between gap-2">
          <h2 className="text-sm font-semibold text-gray-900">
            Registered Packages ({packages.length})
          </h2>
          <button
            type="button"
            onClick={onBuildPackage}
            className="text-xs font-medium text-blue-600 hover:text-blue-700"
          >
            + Submit build
          </button>
        </div>

        {packages.length === 0 ? (
          <div className="p-5 text-xs text-gray-500">No packages registered yet.</div>
        ) : (
          <>
            {/* Mobile cards */}
            <div className="md:hidden divide-y divide-gray-200">
              {packages.map((p) => (
                <div key={p.id} className="p-4 space-y-2.5 text-xs">
                  <div className="flex items-start justify-between gap-2">
                    <div className="min-w-0">
                      <div className="font-mono font-semibold text-gray-900">{p.name}</div>
                      {p.description && <div className="text-gray-500 mt-0.5">{p.description}</div>}
                    </div>
                    <span className="font-mono text-gray-700 shrink-0">
                      {p.succeeded_count}/{p.build_count} ok
                    </span>
                  </div>
                  {p.upstream_repo_url && (
                    <div className="font-mono text-[11px] text-gray-600 break-all">
                      {p.upstream_repo_url} ({p.default_ref})
                    </div>
                  )}
                  <div className="flex flex-wrap gap-x-3 gap-y-1 font-mono text-[11px] text-gray-500">
                    <span>distros: {p.distros.length ? p.distros.join(", ") : "—"}</span>
                    <span>tags: {p.allowed_tags.length ? p.allowed_tags.join(", ") : "—"}</span>
                  </div>
                  {tags.length > 0 && (
                    <div className="flex items-center gap-2 pt-1">
                      <select
                        value={bindTag}
                        onChange={(e) => setBindTag(e.target.value)}
                        className="flex-1 min-w-0 border border-gray-200 rounded px-2 py-1 text-xs bg-white font-mono"
                      >
                        {tags.map((t) => (
                          <option key={t.id} value={t.name}>
                            {t.name}
                          </option>
                        ))}
                      </select>
                      <button
                        type="button"
                        onClick={async () => {
                          if (!bindTag) return;
                          try {
                            await api.addTagPackage(bindTag, {
                              package_name: p.name,
                              owner: p.owner,
                              blocked: false,
                            });
                            onNotify(`Allowed ${p.name} in ${bindTag}`);
                            onRefresh();
                          } catch (err) {
                            onNotify((err as Error).message);
                          }
                        }}
                        className="px-2.5 py-1 text-xs border border-gray-200 rounded hover:bg-gray-50 shrink-0"
                      >
                        Allow in Tag
                      </button>
                    </div>
                  )}
                </div>
              ))}
            </div>

            {/* Desktop table */}
            <div className="hidden md:block overflow-x-auto">
              <table className="w-full text-sm">
                <thead className="bg-gray-50 text-gray-500 text-xs uppercase">
                  <tr>
                    <th className="text-left px-5 py-2.5 font-medium">Package</th>
                    <th className="text-left px-4 py-2.5 font-medium">Upstream Repo</th>
                    <th className="text-left px-4 py-2.5 font-medium">Distros</th>
                    <th className="text-left px-4 py-2.5 font-medium">Allowed Tags</th>
                    <th className="text-left px-4 py-2.5 font-medium">Builds</th>
                    <th className="text-right px-5 py-2.5 font-medium">Allow in Tag</th>
                  </tr>
                </thead>
                <tbody className="divide-y divide-gray-200">
                  {packages.map((p) => (
                    <tr key={p.id} className="hover:bg-gray-50">
                      <td className="px-5 py-3">
                        <div className="font-mono text-xs font-semibold text-gray-900">
                          {p.name}
                        </div>
                        {p.description && (
                          <div className="text-[11px] text-gray-500">{p.description}</div>
                        )}
                      </td>
                      <td className="px-4 py-3 font-mono text-[11px] text-gray-600 truncate max-w-xs">
                        {p.upstream_repo_url ? `${p.upstream_repo_url} (${p.default_ref})` : "—"}
                      </td>
                      <td className="px-4 py-3 font-mono text-xs text-gray-600">
                        {p.distros.length ? p.distros.join(", ") : "—"}
                      </td>
                      <td className="px-4 py-3 font-mono text-[11px] text-gray-600">
                        {p.allowed_tags.length ? p.allowed_tags.join(", ") : "—"}
                      </td>
                      <td className="px-4 py-3 font-mono text-xs text-gray-700">
                        {p.succeeded_count}/{p.build_count}
                      </td>
                      <td className="px-5 py-3 text-right">
                        {tags.length > 0 ? (
                          <div className="inline-flex items-center gap-1.5">
                            <select
                              value={bindTag}
                              onChange={(e) => setBindTag(e.target.value)}
                              className="border border-gray-200 rounded px-1.5 py-1 text-[11px] bg-white font-mono"
                            >
                              {tags.map((t) => (
                                <option key={t.id} value={t.name}>
                                  {t.name}
                                </option>
                              ))}
                            </select>
                            <button
                              type="button"
                              onClick={async () => {
                                if (!bindTag) return;
                                try {
                                  await api.addTagPackage(bindTag, {
                                    package_name: p.name,
                                    owner: p.owner,
                                    blocked: false,
                                  });
                                  onNotify(`Allowed ${p.name} in ${bindTag}`);
                                  onRefresh();
                                } catch (err) {
                                  onNotify((err as Error).message);
                                }
                              }}
                              className="px-2 py-1 text-[11px] border border-gray-200 rounded hover:bg-gray-50"
                            >
                              Add
                            </button>
                          </div>
                        ) : (
                          <span className="text-xs text-gray-400">No tags</span>
                        )}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          </>
        )}
      </section>

      {/* Register Package Form */}
      <form
        onSubmit={handleCreate}
        className="border border-gray-200 rounded-lg p-4 sm:p-5 bg-white space-y-3"
      >
        <h3 className="text-sm font-semibold">Register Package</h3>
        <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-4 gap-3">
          <input
            value={name}
            onChange={(e) => setName(e.target.value)}
            placeholder="package name"
            className="border border-gray-200 rounded-md px-3 py-1.5 text-xs font-mono"
            required
          />
          <input
            value={repoUrl}
            onChange={(e) => setRepoUrl(e.target.value)}
            placeholder="https://git.example.com/org/repo"
            className="border border-gray-200 rounded-md px-3 py-1.5 text-xs font-mono sm:col-span-2"
            required
          />
          <input
            value={defaultRef}
            onChange={(e) => setDefaultRef(e.target.value)}
            placeholder="default ref (e.g. main)"
            className="border border-gray-200 rounded-md px-3 py-1.5 text-xs font-mono"
          />
        </div>
        <div className="flex flex-col sm:flex-row gap-3">
          <input
            value={description}
            onChange={(e) => setDescription(e.target.value)}
            placeholder="Short description"
            className="flex-1 border border-gray-200 rounded-md px-3 py-1.5 text-xs"
          />
          <input
            value={owner}
            onChange={(e) => setOwner(e.target.value)}
            placeholder="owner"
            className="sm:w-36 border border-gray-200 rounded-md px-3 py-1.5 text-xs font-mono"
          />
          <button
            type="submit"
            className="px-3.5 py-1.5 rounded-md bg-blue-600 text-white text-xs font-medium hover:bg-blue-700 shrink-0"
          >
            Save Package
          </button>
        </div>
      </form>
    </div>
  );
}
