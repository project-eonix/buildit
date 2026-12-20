import { useMemo, useRef, useState } from "react";
import { Search } from "lucide-react";
import { BuildsTable } from "../components/BuildsTable";
import { useSlashFocus } from "../hooks/useKeyboardShortcuts";
import type { BuildRecord, DistroProfileDto, TagRecord } from "../types";

export function BuildsView({
  builds,
  profiles,
  tags,
  onSelect,
  onSelectPackage,
  onSelectTarget,
  onSelectTag,
  onRefresh,
  onNotify,
}: {
  builds: BuildRecord[];
  profiles: DistroProfileDto[];
  tags: TagRecord[];
  onSelect: (b: BuildRecord) => void;
  onSelectPackage: (name: string) => void;
  onSelectTarget: (name: string) => void;
  onSelectTag: (name: string) => void;
  onRefresh: () => void;
  onNotify: (m: string) => void;
}) {
  const [distroFilter, setDistroFilter] = useState("");
  const [stateFilter, setStateFilter] = useState("");
  const [search, setSearch] = useState("");
  const searchInputRef = useRef<HTMLInputElement | null>(null);

  useSlashFocus(searchInputRef);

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

  return (
    <div className="space-y-4">
      <div className="grid grid-cols-1 sm:grid-cols-4 gap-2.5">
        <div className="relative sm:col-span-2">
          <Search className="w-3.5 h-3.5 text-gray-400 absolute left-2.5 top-1/2 -translate-y-1/2 pointer-events-none" />
          <input
            ref={searchInputRef}
            value={search}
            onChange={(e) => setSearch(e.target.value)}
            placeholder="Filter by NVR, package, target, tag, or snapshot ID..."
            className="w-full min-h-[38px] pl-8 pr-9 py-1.5 text-xs border border-gray-200 rounded-md bg-white"
          />
          <kbd className="kbd-hint hidden md:inline-flex absolute right-2 top-1/2 -translate-y-1/2 pointer-events-none">
            /
          </kbd>
        </div>
        <select
          aria-label="Filter builds by distro"
          value={distroFilter}
          onChange={(e) => setDistroFilter(e.target.value)}
          className="min-h-[38px] border border-gray-200 rounded-md px-2.5 py-1.5 text-xs bg-white font-mono"
        >
          <option value="">All distros</option>
          {availableDistros.map((d) => (
            <option key={d} value={d}>
              {d}
            </option>
          ))}
        </select>
        <select
          aria-label="Filter builds by state"
          value={stateFilter}
          onChange={(e) => setStateFilter(e.target.value)}
          className="min-h-[38px] border border-gray-200 rounded-md px-2.5 py-1.5 text-xs bg-white font-mono"
        >
          <option value="">All states</option>
          {availableStates.map((st) => (
            <option key={st} value={st}>
              {st}
            </option>
          ))}
        </select>
      </div>

      <BuildsTable
        builds={filtered}
        tags={tags}
        showPackage={true}
        showTarget={true}
        showSnapshot={true}
        onSelectBuild={onSelect}
        onSelectPackage={onSelectPackage}
        onSelectTarget={onSelectTarget}
        onSelectTag={onSelectTag}
        onRefresh={onRefresh}
        onNotify={onNotify}
      />
    </div>
  );
}
