import { useMemo, useState } from "react";
import { Search } from "lucide-react";
import { api } from "../api";
import { StatusBadge } from "../components/StatusBadge";
import type { BuildRecord, DistroProfileDto, TagRecord } from "../types";

export function BuildsView({
  builds,
  profiles,
  tags,
  onSelect,
  onRefresh,
  onNotify,
}: {
  builds: BuildRecord[];
  profiles: DistroProfileDto[];
  tags: TagRecord[];
  onSelect: (b: BuildRecord) => void;
  onRefresh: () => void;
  onNotify: (m: string) => void;
}) {
  const [distroFilter, setDistroFilter] = useState("");
  const [stateFilter, setStateFilter] = useState("");
  const [search, setSearch] = useState("");
  const [promotingBuildId, setPromotingBuildId] = useState<string | null>(null);
  const [selectedPromoteTag, setSelectedPromoteTag] = useState("");

  const availableDistros = useMemo(() => {
    const set = new Set<string>();
    for (const p of profiles) set.add(p.id);
    for (const b of builds) set.add(b.distro_profile_id);
    return Array.from(set).sort();
  }, [profiles, builds]);

  const availableStates = useMemo(() => {
    const set = new Set<string>();
    for (const b of builds) set.add(b.state);
    return Array.from(set).sort();
  }, [builds]);

  const filtered = useMemo(() => {
    const q = search.trim().toLowerCase();
    return builds.filter((b) => {
      if (distroFilter && b.distro_profile_id !== distroFilter) return false;
      if (stateFilter && b.state !== stateFilter) return false;
      if (q) {
        const hay = [
          b.nvr,
          b.package_name,
          b.target_name,
          b.distro_profile_id,
          b.manifest?.repo_snapshot_id ?? "",
          b.manifest?.base_repo_snapshot_id ?? "",
          b.tags.join(" "),
        ]
          .join(" ")
          .toLowerCase();
        if (!hay.includes(q)) return false;
      }
      return true;
    });
  }, [builds, distroFilter, stateFilter, search]);

  const promotableTagsFor = (b: BuildRecord) =>
    tags.filter(
      (t) =>
        t.distro_profile_id === b.distro_profile_id && !t.archived && !b.tags.includes(t.name)
    );

  const openPromote = (b: BuildRecord) => {
    const candidates = promotableTagsFor(b);
    if (candidates.length === 0) {
      onNotify("No additional tags available for this distribution");
      return;
    }
    setPromotingBuildId(b.id);
    setSelectedPromoteTag(candidates[0].name);
  };

  const confirmPromote = async (b: BuildRecord) => {
    if (!selectedPromoteTag) return;
    try {
      await api.promote(selectedPromoteTag, b.id);
      onNotify(`Promoted ${b.nvr} → ${selectedPromoteTag}`);
      setPromotingBuildId(null);
      onRefresh();
    } catch (e) {
      onNotify((e as Error).message);
    }
  };

  return (
    <div className="space-y-4">
      <div className="grid grid-cols-1 sm:grid-cols-4 gap-2.5">
        <div className="relative sm:col-span-2">
          <Search className="w-3.5 h-3.5 text-gray-400 absolute left-2.5 top-1/2 -translate-y-1/2 pointer-events-none" />
          <input
            value={search}
            onChange={(e) => setSearch(e.target.value)}
            placeholder="Filter by NVR, package, target, tag, or snapshot ID..."
            className="w-full pl-8 pr-3 py-1.5 text-xs border border-gray-200 rounded-md bg-white"
          />
        </div>
        <select
          value={distroFilter}
          onChange={(e) => setDistroFilter(e.target.value)}
          className="border border-gray-200 rounded-md px-2.5 py-1.5 text-xs bg-white font-mono"
        >
          <option value="">All distros</option>
          {availableDistros.map((d) => (
            <option key={d} value={d}>
              {d}
            </option>
          ))}
        </select>
        <select
          value={stateFilter}
          onChange={(e) => setStateFilter(e.target.value)}
          className="border border-gray-200 rounded-md px-2.5 py-1.5 text-xs bg-white font-mono"
        >
          <option value="">All states</option>
          {availableStates.map((st) => (
            <option key={st} value={st}>
              {st}
            </option>
          ))}
        </select>
      </div>

      <div className="border border-gray-200 rounded-lg overflow-hidden bg-white">
        {filtered.length === 0 ? (
          <div className="p-5 text-xs text-gray-500">No builds match the current filter.</div>
        ) : (
          <>
            {/* Mobile cards */}
            <div className="md:hidden divide-y divide-gray-200">
              {filtered.map((b) => {
                const candidates = promotableTagsFor(b);
                const canPromote = !b.is_scratch && b.state === "succeeded" && candidates.length > 0;
                const isPromoting = promotingBuildId === b.id;
                return (
                  <div key={b.id} className="p-4 space-y-2.5 text-xs">
                    <div className="flex items-start justify-between gap-2">
                      <button
                        type="button"
                        onClick={() => onSelect(b)}
                        className="font-mono font-semibold text-blue-600 text-left break-all"
                      >
                        {b.nvr}
                      </button>
                      <StatusBadge state={b.state} />
                    </div>
                    <div className="font-mono text-[11px] text-gray-600 flex flex-wrap gap-x-3 gap-y-1">
                      <span>{b.target_name}</span>
                      <span>{b.distro_profile_id}</span>
                      <span>
                        tags: {b.tags.length ? b.tags.join(", ") : b.is_scratch ? "(scratch)" : "—"}
                      </span>
                      <span>
                        cache:{" "}
                        {b.env_cache_hit === true
                          ? "HIT"
                          : b.env_cache_hit === false
                            ? "MISS"
                            : "—"}
                      </span>
                      {b.manifest?.repo_snapshot_id && (
                        <span className="text-gray-400">{b.manifest.repo_snapshot_id}</span>
                      )}
                    </div>
                    <div className="flex flex-wrap items-center gap-2 pt-1">
                      {canPromote && !isPromoting && (
                        <button
                          type="button"
                          onClick={() => openPromote(b)}
                          className="text-xs font-medium text-gray-700 border border-gray-200 rounded px-2.5 py-1 hover:bg-gray-50"
                        >
                          Promote
                        </button>
                      )}
                      {isPromoting && (
                        <div className="flex flex-wrap items-center gap-1.5 w-full">
                          <select
                            value={selectedPromoteTag}
                            onChange={(e) => setSelectedPromoteTag(e.target.value)}
                            className="flex-1 min-w-0 border border-gray-200 rounded px-2 py-1 text-xs font-mono bg-white"
                          >
                            {candidates.map((t) => (
                              <option key={t.id} value={t.name}>
                                {t.name}
                              </option>
                            ))}
                          </select>
                          <button
                            type="button"
                            onClick={() => confirmPromote(b)}
                            className="px-2.5 py-1 rounded bg-blue-600 text-white text-xs font-medium"
                          >
                            Confirm
                          </button>
                          <button
                            type="button"
                            onClick={() => setPromotingBuildId(null)}
                            className="px-2 py-1 rounded border border-gray-200 text-xs text-gray-600"
                          >
                            Cancel
                          </button>
                        </div>
                      )}
                      <button
                        type="button"
                        onClick={() => onSelect(b)}
                        className="text-xs font-medium text-blue-600 hover:text-blue-700 ml-auto"
                      >
                        Inspect →
                      </button>
                    </div>
                  </div>
                );
              })}
            </div>

            {/* Desktop table */}
            <div className="hidden md:block overflow-x-auto">
              <table className="w-full text-sm">
                <thead className="bg-gray-50 text-gray-500 text-xs uppercase">
                  <tr>
                    <th className="text-left px-5 py-2.5 font-medium">NVR</th>
                    <th className="text-left px-4 py-2.5 font-medium">Target</th>
                    <th className="text-left px-4 py-2.5 font-medium">Tags</th>
                    <th className="text-left px-4 py-2.5 font-medium">Snapshot</th>
                    <th className="text-left px-4 py-2.5 font-medium">Cache</th>
                    <th className="text-left px-4 py-2.5 font-medium">State</th>
                    <th className="text-right px-5 py-2.5 font-medium">Actions</th>
                  </tr>
                </thead>
                <tbody className="divide-y divide-gray-200">
                  {filtered.map((b) => {
                    const candidates = promotableTagsFor(b);
                    const canPromote =
                      !b.is_scratch && b.state === "succeeded" && candidates.length > 0;
                    const isPromoting = promotingBuildId === b.id;
                    return (
                      <tr key={b.id} className="hover:bg-gray-50">
                        <td
                          onClick={() => onSelect(b)}
                          className="px-5 py-3 font-mono text-xs font-medium text-blue-600 cursor-pointer"
                        >
                          {b.nvr}
                        </td>
                        <td className="px-4 py-3 text-xs text-gray-600">{b.target_name}</td>
                        <td className="px-4 py-3 text-xs text-gray-600 font-mono">
                          {b.tags.length ? b.tags.join(", ") : b.is_scratch ? "(scratch)" : "—"}
                        </td>
                        <td className="px-4 py-3 font-mono text-[11px] text-gray-500">
                          {b.manifest?.repo_snapshot_id ?? "—"}
                        </td>
                        <td className="px-4 py-3 font-mono text-xs text-gray-600">
                          {b.env_cache_hit === true
                            ? "HIT"
                            : b.env_cache_hit === false
                              ? "MISS"
                              : "—"}
                        </td>
                        <td className="px-4 py-3">
                          <StatusBadge state={b.state} />
                        </td>
                        <td className="px-5 py-3 text-right">
                          <div className="inline-flex items-center gap-2">
                            {canPromote && !isPromoting && (
                              <button
                                type="button"
                                onClick={() => openPromote(b)}
                                className="text-xs font-medium text-gray-700 border border-gray-200 rounded px-2 py-1 hover:bg-gray-50"
                              >
                                Promote
                              </button>
                            )}
                            {isPromoting && (
                              <div className="inline-flex items-center gap-1">
                                <select
                                  value={selectedPromoteTag}
                                  onChange={(e) => setSelectedPromoteTag(e.target.value)}
                                  className="border border-gray-200 rounded px-1.5 py-1 text-[11px] font-mono bg-white"
                                >
                                  {candidates.map((t) => (
                                    <option key={t.id} value={t.name}>
                                      {t.name}
                                    </option>
                                  ))}
                                </select>
                                <button
                                  type="button"
                                  onClick={() => confirmPromote(b)}
                                  className="px-2 py-1 rounded bg-blue-600 text-white text-[11px] font-medium"
                                >
                                  Go
                                </button>
                                <button
                                  type="button"
                                  onClick={() => setPromotingBuildId(null)}
                                  className="px-1.5 py-1 rounded border border-gray-200 text-[11px] text-gray-600"
                                >
                                  ×
                                </button>
                              </div>
                            )}
                            <button
                              type="button"
                              onClick={() => onSelect(b)}
                              className="text-xs font-medium text-blue-600 hover:text-blue-700"
                            >
                              Inspect
                            </button>
                          </div>
                        </td>
                      </tr>
                    );
                  })}
                </tbody>
              </table>
            </div>
          </>
        )}
      </div>
    </div>
  );
}
