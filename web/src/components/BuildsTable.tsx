import { useState } from "react";
import { api, formatTimestamp } from "../api";
import { StatusBadge } from "./StatusBadge";
import type { BuildRecord, TagRecord } from "../types";

/**
 * Shared responsive builds list (cards on mobile, table on desktop) with
 * keyboard-accessible clickable links for NVR, package, target, and tags.
 */
export function BuildsTable({
  builds,
  tags,
  showPackage = true,
  showTarget = true,
  showSnapshot = false,
  emptyMessage = "No builds match the current filter.",
  onSelectBuild,
  onSelectPackage,
  onSelectTarget,
  onSelectTag,
  onRefresh,
  onNotify,
}: {
  builds: BuildRecord[];
  tags: TagRecord[];
  showPackage?: boolean;
  showTarget?: boolean;
  showSnapshot?: boolean;
  emptyMessage?: string;
  onSelectBuild: (b: BuildRecord) => void;
  onSelectPackage?: (name: string) => void;
  onSelectTarget?: (name: string) => void;
  onSelectTag?: (name: string) => void;
  onRefresh: () => void;
  onNotify: (m: string) => void;
}) {
  const [promotingBuildId, setPromotingBuildId] = useState<string | null>(null);
  const [selectedPromoteTag, setSelectedPromoteTag] = useState("");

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

  if (builds.length === 0) {
    return (
      <div className="p-5 text-xs text-gray-500 border border-gray-200 rounded-lg bg-white">
        {emptyMessage}
      </div>
    );
  }

  return (
    <div className="border border-gray-200 rounded-lg overflow-hidden bg-white">
      {/* Mobile cards */}
      <div className="md:hidden divide-y divide-gray-200">
        {builds.map((b) => {
          const candidates = promotableTagsFor(b);
          const canPromote = !b.is_scratch && b.state === "succeeded" && candidates.length > 0;
          const isPromoting = promotingBuildId === b.id;
          return (
            <div key={b.id} className="p-4 space-y-2.5 text-xs">
              <div className="flex items-start justify-between gap-2">
                <button
                  type="button"
                  onClick={() => onSelectBuild(b)}
                  className="font-mono font-semibold text-blue-600 hover:text-blue-700 text-left break-all"
                >
                  {b.nvr}
                </button>
                <StatusBadge state={b.state} />
              </div>

              <div className="font-mono text-[11px] text-gray-600 flex flex-wrap items-center gap-x-2.5 gap-y-1">
                {showPackage &&
                  (onSelectPackage ? (
                    <button
                      type="button"
                      onClick={() => onSelectPackage(b.package_name)}
                      className="text-gray-700 hover:text-blue-600 underline decoration-gray-300"
                    >
                      {b.package_name}
                    </button>
                  ) : (
                    <span>{b.package_name}</span>
                  ))}
                {showTarget &&
                  (onSelectTarget ? (
                    <button
                      type="button"
                      onClick={() => onSelectTarget(b.target_name)}
                      className="text-gray-700 hover:text-blue-600 underline decoration-gray-300"
                    >
                      {b.target_name}
                    </button>
                  ) : (
                    <span>{b.target_name}</span>
                  ))}
                <span>{b.distro_profile_id}</span>
                {b.is_scratch && (
                  <span className="px-1.5 py-0.5 rounded bg-gray-100 text-gray-600 text-[10px]">
                    scratch
                  </span>
                )}
              </div>

              <div className="flex flex-wrap items-center gap-1.5">
                {b.tags.length > 0 ? (
                  b.tags.map((tg) =>
                    onSelectTag ? (
                      <button
                        key={tg}
                        type="button"
                        onClick={() => onSelectTag(tg)}
                        className="font-mono text-[11px] px-1.5 py-0.5 rounded bg-gray-50 border border-gray-200 text-gray-700 hover:border-blue-300 hover:text-blue-700"
                      >
                        {tg}
                      </button>
                    ) : (
                      <span
                        key={tg}
                        className="font-mono text-[11px] px-1.5 py-0.5 rounded bg-gray-50 border border-gray-200 text-gray-700"
                      >
                        {tg}
                      </span>
                    )
                  )
                ) : (
                  <span className="text-[11px] text-gray-400 font-mono">
                    {b.is_scratch ? "(unsigned scratch)" : "untagged"}
                  </span>
                )}
                <span className="ml-auto text-[11px] text-gray-400 font-mono">
                  {formatTimestamp(b.created_at)}
                </span>
              </div>

              <div className="flex flex-wrap items-center gap-2 pt-1">
                {canPromote && !isPromoting && (
                  <button
                    type="button"
                    onClick={() => openPromote(b)}
                    className="min-h-[34px] text-xs font-medium text-gray-700 border border-gray-200 rounded px-3 py-1 hover:bg-gray-50"
                  >
                    Promote
                  </button>
                )}
                {isPromoting && (
                  <div className="flex flex-wrap items-center gap-1.5 w-full">
                    <select
                      value={selectedPromoteTag}
                      onChange={(e) => setSelectedPromoteTag(e.target.value)}
                      className="flex-1 min-w-0 min-h-[34px] border border-gray-200 rounded px-2 py-1 text-xs font-mono bg-white"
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
                      className="min-h-[34px] px-3 py-1 rounded bg-blue-600 text-white text-xs font-medium"
                    >
                      Confirm
                    </button>
                    <button
                      type="button"
                      onClick={() => setPromotingBuildId(null)}
                      className="min-h-[34px] px-2.5 py-1 rounded border border-gray-200 text-xs text-gray-600"
                    >
                      Cancel
                    </button>
                  </div>
                )}
                <button
                  type="button"
                  onClick={() => onSelectBuild(b)}
                  className="min-h-[34px] px-2 text-xs font-medium text-blue-600 hover:text-blue-700 ml-auto"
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
              {showPackage && <th className="text-left px-4 py-2.5 font-medium">Package</th>}
              {showTarget && <th className="text-left px-4 py-2.5 font-medium">Target</th>}
              <th className="text-left px-4 py-2.5 font-medium">Tags</th>
              {showSnapshot && <th className="text-left px-4 py-2.5 font-medium">Snapshot</th>}
              <th className="text-left px-4 py-2.5 font-medium">Cache</th>
              <th className="text-left px-4 py-2.5 font-medium">State</th>
              <th className="text-right px-5 py-2.5 font-medium">Actions</th>
            </tr>
          </thead>
          <tbody className="divide-y divide-gray-200">
            {builds.map((b) => {
              const candidates = promotableTagsFor(b);
              const canPromote =
                !b.is_scratch && b.state === "succeeded" && candidates.length > 0;
              const isPromoting = promotingBuildId === b.id;
              return (
                <tr key={b.id} className="hover:bg-gray-50">
                  <td className="px-5 py-3">
                    <div className="flex items-center gap-2">
                      <button
                        type="button"
                        onClick={() => onSelectBuild(b)}
                        className="font-mono text-xs font-medium text-blue-600 hover:text-blue-700 text-left break-all"
                      >
                        {b.nvr}
                      </button>
                      {b.is_scratch && (
                        <span className="text-[10px] font-mono px-1.5 py-0.5 rounded bg-gray-100 text-gray-600 shrink-0">
                          scratch
                        </span>
                      )}
                    </div>
                  </td>
                  {showPackage && (
                    <td className="px-4 py-3 font-mono text-xs">
                      {onSelectPackage ? (
                        <button
                          type="button"
                          onClick={() => onSelectPackage(b.package_name)}
                          className="text-gray-700 hover:text-blue-600 hover:underline"
                        >
                          {b.package_name}
                        </button>
                      ) : (
                        <span className="text-gray-600">{b.package_name}</span>
                      )}
                    </td>
                  )}
                  {showTarget && (
                    <td className="px-4 py-3 font-mono text-xs">
                      {onSelectTarget ? (
                        <button
                          type="button"
                          onClick={() => onSelectTarget(b.target_name)}
                          className="text-gray-700 hover:text-blue-600 hover:underline"
                        >
                          {b.target_name}
                        </button>
                      ) : (
                        <span className="text-gray-600">{b.target_name}</span>
                      )}
                    </td>
                  )}
                  <td className="px-4 py-3">
                    {b.tags.length > 0 ? (
                      <div className="flex flex-wrap gap-1">
                        {b.tags.map((tg) =>
                          onSelectTag ? (
                            <button
                              key={tg}
                              type="button"
                              onClick={() => onSelectTag(tg)}
                              className="font-mono text-[11px] px-1.5 py-0.5 rounded bg-gray-50 border border-gray-200 text-gray-700 hover:border-blue-300 hover:text-blue-700"
                            >
                              {tg}
                            </button>
                          ) : (
                            <span
                              key={tg}
                              className="font-mono text-[11px] px-1.5 py-0.5 rounded bg-gray-50 border border-gray-200 text-gray-700"
                            >
                              {tg}
                            </span>
                          )
                        )}
                      </div>
                    ) : (
                      <span className="text-xs font-mono text-gray-400">
                        {b.is_scratch ? "(scratch)" : "—"}
                      </span>
                    )}
                  </td>
                  {showSnapshot && (
                    <td className="px-4 py-3 font-mono text-[11px] text-gray-500">
                      {b.manifest?.repo_snapshot_id ?? "—"}
                    </td>
                  )}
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
                  <td className="px-5 py-3 text-right whitespace-nowrap">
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
                        onClick={() => onSelectBuild(b)}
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
    </div>
  );
}
