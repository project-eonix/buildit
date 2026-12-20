import { formatBytes } from "../api";
import { StatusBadge } from "../components/StatusBadge";
import type { BuildRecord, DistroProfileDto, OverviewStats, WorkerRecord } from "../types";

function MetricCard({ label, value, sub }: { label: string; value: string; sub?: string }) {
  return (
    <div className="border border-gray-200 rounded-lg p-4 sm:p-5 bg-white min-w-0">
      <div className="text-xs font-medium text-gray-500">{label}</div>
      <div className="mt-1.5 sm:mt-2 text-2xl font-semibold tracking-tight text-gray-900">
        {value}
      </div>
      {sub && (
        <div className="mt-1 text-xs text-gray-500 break-words leading-relaxed" title={sub}>
          {sub}
        </div>
      )}
    </div>
  );
}

export function OverviewView({
  stats,
  builds,
  workers,
  profiles,
  snapshotCount,
  onSelectBuild,
  onNewBuild,
}: {
  stats: OverviewStats | null;
  builds: BuildRecord[];
  workers: WorkerRecord[];
  profiles: DistroProfileDto[];
  snapshotCount: number;
  onSelectBuild: (b: BuildRecord) => void;
  onNewBuild: () => void;
}) {
  const uniqueWorkerArches = Array.from(
    new Set(workers.filter((w) => w.status === "online").map((w) => w.arch))
  );
  const profileSummary =
    profiles.length === 0
      ? "No profiles loaded"
      : profiles.length <= 3
        ? profiles.map((p) => p.display_name).join(" · ")
        : `${profiles
            .slice(0, 2)
            .map((p) => p.display_name)
            .join(" · ")} +${profiles.length - 2} more`;

  return (
    <div className="space-y-6">
      <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-4 gap-3 sm:gap-4">
        <MetricCard
          label="Total Builds"
          value={String(stats?.total_builds ?? 0)}
          sub={`${stats?.succeeded_builds ?? 0} succeeded · ${stats?.active_builds ?? 0} active`}
        />
        <MetricCard
          label="Env Cache Hit Rate"
          value={`${stats?.cache_hit_rate ?? 0}%`}
          sub={`${stats?.env_image_count ?? 0} images (${formatBytes(
            stats?.env_storage_bytes ?? 0
          )}) · ${snapshotCount} snapshots`}
        />
        <MetricCard
          label="Online Workers"
          value={String(stats?.online_workers ?? 0)}
          sub={uniqueWorkerArches.length ? uniqueWorkerArches.join(", ") : "none connected"}
        />
        <MetricCard
          label="Distro Profiles"
          value={String(stats?.distro_count ?? profiles.length)}
          sub={profileSummary}
        />
      </div>

      <section className="border border-gray-200 rounded-lg bg-white overflow-hidden">
        <div className="px-4 sm:px-5 py-3.5 border-b border-gray-200 flex items-center justify-between gap-2">
          <h2 className="text-sm font-semibold text-gray-900">Recent Builds</h2>
          <button
            type="button"
            onClick={onNewBuild}
            className="text-xs font-medium text-blue-600 hover:text-blue-700"
          >
            + Submit build
          </button>
        </div>

        {builds.length === 0 ? (
          <div className="p-5 text-xs text-gray-500">No builds recorded yet.</div>
        ) : (
          <>
            {/* Mobile card list */}
            <div className="md:hidden divide-y divide-gray-200">
              {builds.slice(0, 8).map((b) => (
                <button
                  key={b.id}
                  type="button"
                  onClick={() => onSelectBuild(b)}
                  className="w-full text-left p-4 hover:bg-gray-50 space-y-2"
                >
                  <div className="flex items-start justify-between gap-2">
                    <div className="font-mono text-xs font-medium text-gray-900 break-all">
                      {b.nvr}
                      {b.is_scratch && (
                        <span className="ml-1.5 inline-block whitespace-nowrap text-[10px] font-sans px-1.5 py-0.5 rounded bg-gray-100 text-gray-600">
                          scratch
                        </span>
                      )}
                    </div>
                    <StatusBadge state={b.state} />
                  </div>
                  <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-[11px] text-gray-500 font-mono">
                    <span>{b.distro_profile_id}</span>
                    <span>{b.arches.join(", ") || "default"}</span>
                    <span>
                      cache:{" "}
                      {b.env_cache_hit === true
                        ? "HIT"
                        : b.env_cache_hit === false
                          ? "REBUILT"
                          : "—"}
                    </span>
                    {b.manifest?.repo_snapshot_id && (
                      <span className="text-gray-400">{b.manifest.repo_snapshot_id}</span>
                    )}
                  </div>
                </button>
              ))}
            </div>

            {/* Desktop table */}
            <div className="hidden md:block overflow-x-auto">
              <table className="w-full text-sm">
                <thead className="bg-gray-50 text-gray-500 text-xs uppercase">
                  <tr>
                    <th className="text-left px-5 py-2.5 font-medium">NVR</th>
                    <th className="text-left px-4 py-2.5 font-medium">Distro</th>
                    <th className="text-left px-4 py-2.5 font-medium">Arch</th>
                    <th className="text-left px-4 py-2.5 font-medium">Snapshot</th>
                    <th className="text-left px-4 py-2.5 font-medium">Env Cache</th>
                    <th className="text-left px-4 py-2.5 font-medium">State</th>
                  </tr>
                </thead>
                <tbody className="divide-y divide-gray-200">
                  {builds.slice(0, 8).map((b) => (
                    <tr
                      key={b.id}
                      onClick={() => onSelectBuild(b)}
                      className="hover:bg-gray-50 cursor-pointer"
                    >
                      <td className="px-5 py-3 font-mono text-xs font-medium text-gray-900">
                        {b.nvr}
                        {b.is_scratch && (
                          <span className="ml-2 text-[10px] font-sans px-1.5 py-0.5 rounded bg-gray-100 text-gray-600">
                            scratch
                          </span>
                        )}
                      </td>
                      <td className="px-4 py-3 text-xs text-gray-600">{b.distro_profile_id}</td>
                      <td className="px-4 py-3 font-mono text-xs text-gray-600">
                        {b.arches.join(", ") || "—"}
                      </td>
                      <td className="px-4 py-3 font-mono text-[11px] text-gray-500">
                        {b.manifest?.repo_snapshot_id ?? "—"}
                      </td>
                      <td className="px-4 py-3 font-mono text-xs text-gray-600">
                        {b.env_cache_hit === true
                          ? "HIT"
                          : b.env_cache_hit === false
                            ? "REBUILT"
                            : "—"}
                      </td>
                      <td className="px-4 py-3">
                        <StatusBadge state={b.state} />
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          </>
        )}
      </section>
    </div>
  );
}
