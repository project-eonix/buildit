import { useMemo, useRef, useState } from "react";
import { CornerDownRight, Search } from "lucide-react";
import { api, formatDuration, formatTimestamp } from "../api";
import { TaskStateBadge } from "../components/TaskDetailDrawer";
import { useSlashFocus } from "../hooks/useKeyboardShortcuts";
import type { TaskCounts, TaskRecord } from "../types";

type QuickTab = "all" | "active" | "builds" | "repo" | "maintenance" | "failed";

const BUILD_KINDS = new Set(["build", "prep", "env", "sign", "repro_verify"]);
const REPO_KINDS = new Set(["repo", "promote", "merge_side_tag", "repo_refresh"]);
const MAINT_KINDS = new Set(["env_warm", "env_gc", "mirror_sync"]);

const TABS: { key: QuickTab; label: string }[] = [
  { key: "all", label: "All" },
  { key: "active", label: "Active" },
  { key: "builds", label: "Builds" },
  { key: "repo", label: "Repo & Tags" },
  { key: "maintenance", label: "Maintenance" },
  { key: "failed", label: "Failed" },
];

interface DisplayRow {
  task: TaskRecord;
  depth: number;
}

export function TasksView({
  tasks,
  counts,
  onSelectTask,
  onOpenBuild,
  onRefresh,
  onNotify,
}: {
  tasks: TaskRecord[];
  counts: TaskCounts | null;
  onSelectTask: (t: TaskRecord) => void;
  onOpenBuild: (buildId: string) => void;
  onRefresh: () => void;
  onNotify: (msg: string) => void;
}) {
  const [quickTab, setQuickTab] = useState<QuickTab>("all");
  const [kindFilter, setKindFilter] = useState("");
  const [archFilter, setArchFilter] = useState("");
  const [search, setSearch] = useState("");
  const [showSubtasks, setShowSubtasks] = useState(true);
  const searchInputRef = useRef<HTMLInputElement | null>(null);

  useSlashFocus(searchInputRef);

  const availableKinds = useMemo(() => {
    const set = new Set<string>();
    for (const t of tasks) set.add(t.kind);
    return Array.from(set).sort();
  }, [tasks]);

  const availableArches = useMemo(() => {
    const set = new Set<string>();
    for (const t of tasks) set.add(t.arch);
    return Array.from(set).sort();
  }, [tasks]);

  const filtered = useMemo(() => {
    const q = search.trim().toLowerCase();
    return tasks.filter((t) => {
      if (quickTab === "active" && ["succeeded", "failed", "canceled"].includes(t.state)) {
        return false;
      }
      if (quickTab === "builds" && !BUILD_KINDS.has(t.kind)) return false;
      if (quickTab === "repo" && !REPO_KINDS.has(t.kind)) return false;
      if (quickTab === "maintenance" && !MAINT_KINDS.has(t.kind)) return false;
      if (quickTab === "failed" && t.state !== "failed") return false;
      if (kindFilter && t.kind !== kindFilter) return false;
      if (archFilter && t.arch !== archFilter) return false;
      if (!showSubtasks && t.parent_task_id) return false;
      if (q) {
        const hay = [
          t.id,
          t.method,
          t.kind,
          t.label,
          t.owner,
          t.worker_name ?? "hub",
          t.arch,
          t.build_nvr ?? "",
          t.package_name ?? "",
          t.target_name ?? "",
          t.error_message ?? "",
        ]
          .join(" ")
          .toLowerCase();
        if (!hay.includes(q)) return false;
      }
      return true;
    });
  }, [tasks, quickTab, kindFilter, archFilter, search, showSubtasks]);

  // Group immediate children under their parent when both are visible (Koji task tree style).
  const displayRows: DisplayRow[] = useMemo(() => {
    if (!showSubtasks) {
      return filtered.map((task) => ({ task, depth: 0 }));
    }
    const visibleIds = new Set(filtered.map((t) => t.id));
    const childrenByParent = new Map<string, TaskRecord[]>();
    const roots: TaskRecord[] = [];
    for (const t of filtered) {
      if (t.parent_task_id && visibleIds.has(t.parent_task_id)) {
        const list = childrenByParent.get(t.parent_task_id) ?? [];
        list.push(t);
        childrenByParent.set(t.parent_task_id, list);
      } else {
        roots.push(t);
      }
    }
    const out: DisplayRow[] = [];
    const visit = (node: TaskRecord, depth: number) => {
      out.push({ task: node, depth });
      const kids = childrenByParent.get(node.id);
      if (kids) {
        kids.sort((a, b) => a.created_at.localeCompare(b.created_at));
        for (const k of kids) visit(k, Math.min(depth + 1, 3));
      }
    };
    for (const r of roots) visit(r, 0);
    return out;
  }, [filtered, showSubtasks]);

  const activeCount = counts?.active ?? tasks.filter((t) => !["succeeded", "failed", "canceled"].includes(t.state)).length;
  const runningCount = counts?.running ?? tasks.filter((t) => t.state === "running").length;
  const queuedCount = counts?.queued ?? tasks.filter((t) => t.state === "queued").length;
  const failedCount = counts?.failed ?? tasks.filter((t) => t.state === "failed").length;

  const handleCancel = async (e: React.MouseEvent, t: TaskRecord) => {
    e.stopPropagation();
    try {
      await api.cancelTask(t.id);
      onNotify(`Canceled ${t.method} (${t.id.slice(0, 8)})`);
      onRefresh();
    } catch (err) {
      onNotify((err as Error).message);
    }
  };

  return (
    <div className="space-y-4">
      {/* Live summary cards */}
      <div className="grid grid-cols-2 sm:grid-cols-4 gap-3">
        <button
          type="button"
          onClick={() => setQuickTab(quickTab === "active" ? "all" : "active")}
          className={`text-left p-3.5 rounded-lg border transition-colors ${
            quickTab === "active"
              ? "border-blue-300 bg-blue-50"
              : "border-gray-200 bg-white hover:bg-gray-50"
          }`}
        >
          <div className="text-[11px] font-medium text-gray-500 uppercase">Active</div>
          <div className="mt-1 font-mono text-xl font-semibold text-gray-900">{activeCount}</div>
        </button>
        <button
          type="button"
          onClick={() => setQuickTab("active")}
          className="text-left p-3.5 rounded-lg border border-gray-200 bg-white hover:bg-gray-50"
        >
          <div className="text-[11px] font-medium text-gray-500 uppercase">Running</div>
          <div className="mt-1 font-mono text-xl font-semibold text-blue-600">{runningCount}</div>
        </button>
        <button
          type="button"
          onClick={() => setQuickTab("active")}
          className="text-left p-3.5 rounded-lg border border-gray-200 bg-white hover:bg-gray-50"
        >
          <div className="text-[11px] font-medium text-gray-500 uppercase">Queued</div>
          <div className="mt-1 font-mono text-xl font-semibold text-gray-900">{queuedCount}</div>
        </button>
        <button
          type="button"
          onClick={() => setQuickTab(quickTab === "failed" ? "all" : "failed")}
          className={`text-left p-3.5 rounded-lg border transition-colors ${
            quickTab === "failed"
              ? "border-rose-300 bg-rose-50"
              : "border-gray-200 bg-white hover:bg-gray-50"
          }`}
        >
          <div className="text-[11px] font-medium text-gray-500 uppercase">Failed</div>
          <div className="mt-1 font-mono text-xl font-semibold text-rose-600">{failedCount}</div>
        </button>
      </div>

      {/* Category tabs */}
      <div className="border-b border-gray-200 flex items-center gap-1 overflow-x-auto">
        {TABS.map((t) => {
          const active = quickTab === t.key;
          return (
            <button
              key={t.key}
              type="button"
              onClick={() => setQuickTab(t.key)}
              className={`px-3 py-2 text-xs font-medium border-b-2 whitespace-nowrap transition-colors ${
                active
                  ? "border-blue-600 text-blue-600"
                  : "border-transparent text-gray-500 hover:text-gray-800"
              }`}
            >
              {t.label}
              {t.key === "active" && activeCount > 0 && (
                <span className="ml-1.5 px-1.5 py-0.5 rounded-full text-[10px] font-mono bg-blue-100 text-blue-700">
                  {activeCount}
                </span>
              )}
              {t.key === "failed" && failedCount > 0 && (
                <span className="ml-1.5 px-1.5 py-0.5 rounded-full text-[10px] font-mono bg-rose-100 text-rose-700">
                  {failedCount}
                </span>
              )}
            </button>
          );
        })}
      </div>

      {/* Filters */}
      <div className="grid grid-cols-1 sm:grid-cols-5 gap-2.5 items-center">
        <div className="relative sm:col-span-2">
          <Search className="w-3.5 h-3.5 text-gray-400 absolute left-2.5 top-1/2 -translate-y-1/2 pointer-events-none" />
          <input
            ref={searchInputRef}
            value={search}
            onChange={(e) => setSearch(e.target.value)}
            placeholder="Search ID, method, package, owner, worker..."
            className="w-full min-h-[38px] pl-8 pr-9 py-1.5 text-xs border border-gray-200 rounded-md bg-white"
          />
          <kbd className="kbd-hint hidden md:inline-flex absolute right-2 top-1/2 -translate-y-1/2 pointer-events-none">
            /
          </kbd>
        </div>
        <select
          aria-label="Filter tasks by kind"
          value={kindFilter}
          onChange={(e) => setKindFilter(e.target.value)}
          className="min-h-[38px] border border-gray-200 rounded-md px-2.5 py-1.5 text-xs bg-white font-mono"
        >
          <option value="">All kinds</option>
          {availableKinds.map((k) => (
            <option key={k} value={k}>
              {k}
            </option>
          ))}
        </select>
        <select
          aria-label="Filter tasks by arch"
          value={archFilter}
          onChange={(e) => setArchFilter(e.target.value)}
          className="min-h-[38px] border border-gray-200 rounded-md px-2.5 py-1.5 text-xs bg-white font-mono"
        >
          <option value="">All arches</option>
          {availableArches.map((a) => (
            <option key={a} value={a}>
              {a}
            </option>
          ))}
        </select>
        <label className="inline-flex items-center gap-2 text-xs text-gray-600 select-none cursor-pointer px-1">
          <input
            type="checkbox"
            checked={showSubtasks}
            onChange={(e) => setShowSubtasks(e.target.checked)}
            className="rounded border-gray-300 text-blue-600 focus:ring-blue-500"
          />
          <span>Show subtasks</span>
        </label>
      </div>

      {/* Task table / cards */}
      {displayRows.length === 0 ? (
        <div className="p-6 text-xs text-gray-500 border border-gray-200 rounded-lg bg-white text-center">
          No tasks match the current filter.
        </div>
      ) : (
        <div className="border border-gray-200 rounded-lg overflow-hidden bg-white">
          {/* Mobile cards */}
          <div className="md:hidden divide-y divide-gray-200">
            {displayRows.map(({ task: t, depth }) => (
                <div
                  key={t.id}
                  onClick={() => onSelectTask(t)}
                  className="p-4 space-y-2 text-xs cursor-pointer hover:bg-gray-50"
                  style={{ paddingLeft: `${16 + depth * 16}px` }}
                >
                  <div className="flex items-start justify-between gap-2">
                    <div className="flex items-center gap-1.5 min-w-0">
                      {depth > 0 && <CornerDownRight className="w-3.5 h-3.5 text-gray-400 shrink-0" />}
                      <span className="font-mono font-semibold text-blue-600">{t.method}</span>
                      <span className="font-mono text-[11px] text-gray-400">{t.id.slice(0, 8)}</span>
                    </div>
                    <TaskStateBadge state={t.state} stage={t.stage} />
                  </div>
                  <div className="font-mono text-gray-800 break-all">{t.label}</div>
                  <div className="flex flex-wrap items-center gap-x-3 gap-y-1 font-mono text-[11px] text-gray-500">
                    <span>{t.arch}</span>
                    <span>{t.owner}</span>
                    <span>{t.worker_name ?? "hub"}</span>
                    <span className="ml-auto">{formatDuration(t.duration_ms)}</span>
                  </div>
                </div>
            ))}
          </div>

          {/* Desktop table */}
          <div className="hidden md:block overflow-x-auto">
            <table className="w-full table-fixed text-sm">
              <thead className="bg-gray-50 text-gray-500 text-[11px] uppercase">
                <tr>
                  <th className="w-[96px] text-left px-3 py-2.5 font-medium">ID</th>
                  <th className="w-[126px] text-left px-2 py-2.5 font-medium">Method</th>
                  <th className="text-left px-2 py-2.5 font-medium">Target / Label</th>
                  <th className="w-[68px] text-left px-2 py-2.5 font-medium">Arch</th>
                  <th className="w-[132px] text-left px-2 py-2.5 font-medium">Owner / Worker</th>
                  <th className="w-[152px] text-left px-2 py-2.5 font-medium">State</th>
                  <th className="w-[90px] text-left px-2 py-2.5 font-medium">Timing</th>
                  <th className="w-[68px] text-right px-3 py-2.5 font-medium">Actions</th>
                </tr>
              </thead>
              <tbody className="divide-y divide-gray-200">
                {displayRows.map(({ task: t, depth }) => {
                  const isTerminal = ["succeeded", "failed", "canceled"].includes(t.state);
                  const ts = t.started_at ?? t.created_at;
                  const shortTime = (() => {
                    const d = new Date(ts);
                    if (Number.isNaN(d.getTime())) return ts;
                    return d.toLocaleTimeString([], {
                      hour: "2-digit",
                      minute: "2-digit",
                      second: "2-digit",
                      hour12: false,
                    });
                  })();
                  return (
                    <tr
                      key={t.id}
                      onClick={() => onSelectTask(t)}
                      className="hover:bg-gray-50 cursor-pointer"
                    >
                      <td className="px-3 py-2.5 font-mono text-xs text-gray-600 whitespace-nowrap">
                        <div
                          className="inline-flex items-center gap-1"
                          style={{ paddingLeft: `${depth * 12}px` }}
                        >
                          {depth > 0 && (
                            <CornerDownRight className="w-3 h-3 text-gray-400 shrink-0" />
                          )}
                          <span className="text-blue-600 font-medium">{t.id.slice(0, 8)}</span>
                        </div>
                      </td>
                      <td className="px-2.5 py-2.5">
                        <div className="font-mono text-xs font-medium text-gray-900 truncate">
                          {t.method}
                        </div>
                        <div className="font-mono text-[10px] text-gray-400 truncate">
                          {t.kind}
                        </div>
                      </td>
                      <td className="px-2.5 py-2.5">
                        {t.build_id ? (
                          <button
                            type="button"
                            title={t.label}
                            onClick={(e) => {
                              e.stopPropagation();
                              onOpenBuild(t.build_id!);
                            }}
                            className="font-mono text-xs text-gray-800 hover:text-blue-600 hover:underline truncate block w-full text-left"
                          >
                            {t.label}
                          </button>
                        ) : (
                          <span
                            title={t.label}
                            className="font-mono text-xs text-gray-700 truncate block"
                          >
                            {t.label}
                          </span>
                        )}
                      </td>
                      <td className="px-2 py-2.5 font-mono text-[11px] text-gray-600 truncate">
                        {t.arch}
                      </td>
                      <td className="px-2.5 py-2.5 font-mono text-[11px] text-gray-600">
                        <div className="truncate" title={t.owner}>
                          {t.owner}
                        </div>
                        <div
                          className="text-gray-400 truncate"
                          title={t.worker_name ?? "hub"}
                        >
                          {t.worker_name ?? "hub"}
                        </div>
                      </td>
                      <td className="px-2.5 py-2.5">
                        <TaskStateBadge state={t.state} stage={t.stage} />
                      </td>
                      <td
                        className="px-2.5 py-2.5 font-mono text-[11px] text-gray-500 whitespace-nowrap"
                        title={formatTimestamp(ts)}
                      >
                        <div>{shortTime}</div>
                        <div className="text-gray-400">{formatDuration(t.duration_ms)}</div>
                      </td>
                      <td className="px-3 py-2.5 text-right whitespace-nowrap">
                        <div className="inline-flex flex-col items-end gap-0.5">
                          <button
                            type="button"
                            onClick={(e) => {
                              e.stopPropagation();
                              onSelectTask(t);
                            }}
                            className="text-xs font-medium text-blue-600 hover:text-blue-700"
                          >
                            Inspect
                          </button>
                          {!isTerminal && (
                            <button
                              type="button"
                              onClick={(e) => handleCancel(e, t)}
                              className="text-[11px] font-medium text-rose-600 hover:text-rose-700"
                            >
                              Cancel
                            </button>
                          )}
                        </div>
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
        </div>
      )}
    </div>
  );
}
