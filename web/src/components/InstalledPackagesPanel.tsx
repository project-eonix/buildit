import { useMemo, useState } from "react";
import { Copy, Search, ArrowUpRight } from "lucide-react";
import { formatPackageVersion, formatShortHash } from "../api";
import type { InstalledPackage, InstalledPackageSource } from "../types";

interface InstalledPackagesPanelProps {
  packages: InstalledPackage[];
  loading?: boolean;
  emptyMessage?: string;
  onNotify?: (msg: string) => void;
  onLookupImpact?: (pkgName: string, version?: string) => void;
}

export function InstalledPackagesPanel({
  packages,
  loading = false,
  emptyMessage = "No installed package inventory recorded.",
  onNotify,
  onLookupImpact,
}: InstalledPackagesPanelProps) {
  const [query, setQuery] = useState("");
  const [sourceFilter, setSourceFilter] = useState<"all" | InstalledPackageSource>("all");
  const [showAll, setShowAll] = useState(false);

  const counts = useMemo(() => {
    let internal = 0;
    let external = 0;
    for (const p of packages) {
      if (p.source === "internal") internal += 1;
      else external += 1;
    }
    return { all: packages.length, internal, external };
  }, [packages]);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    return packages.filter((p) => {
      if (sourceFilter !== "all" && p.source !== sourceFilter) return false;
      if (!q) return true;
      const hay = [p.name, p.epoch ?? "", p.version, p.release ?? "", p.arch ?? "", p.checksum ?? ""]
        .join(" ")
        .toLowerCase();
      return hay.includes(q);
    });
  }, [packages, query, sourceFilter]);

  const visible = showAll ? filtered : filtered.slice(0, 60);

  const copyValue = async (val: string) => {
    try {
      await navigator.clipboard.writeText(val);
      onNotify?.("Copied to clipboard");
    } catch {
      onNotify?.("Clipboard unavailable");
    }
  };

  if (loading) {
    return (
      <div className="border border-gray-200 rounded-md p-4 text-xs text-gray-500 bg-gray-50">
        Loading installed package inventory...
      </div>
    );
  }

  return (
    <div className="space-y-3">
      <div className="flex flex-col sm:flex-row sm:items-center gap-2">
        <div className="relative flex-1 min-w-0">
          <Search className="w-3.5 h-3.5 text-gray-400 absolute left-2.5 top-1/2 -translate-y-1/2 pointer-events-none" />
          <input
            value={query}
            onChange={(e) => {
              setQuery(e.target.value);
              setShowAll(false);
            }}
            placeholder="Filter by name, version, arch, or checksum..."
            className="w-full pl-8 pr-3 py-1.5 text-xs border border-gray-200 rounded-md bg-white focus:outline-none focus:border-blue-500"
          />
        </div>
        <div className="flex items-center gap-1 shrink-0 overflow-x-auto">
          {(["all", "external", "internal"] as const).map((src) => {
            const active = sourceFilter === src;
            const count = counts[src];
            return (
              <button
                key={src}
                type="button"
                onClick={() => {
                  setSourceFilter(src);
                  setShowAll(false);
                }}
                className={`px-2.5 py-1.5 text-xs rounded-md border transition-colors whitespace-nowrap ${
                  active
                    ? "border-blue-200 bg-blue-50 text-blue-700 font-medium"
                    : "border-gray-200 bg-white text-gray-600 hover:bg-gray-50"
                }`}
              >
                {src === "all" ? "All" : src === "external" ? "External" : "Internal"}{" "}
                <span className="font-mono text-[11px] opacity-80">({count})</span>
              </button>
            );
          })}
        </div>
      </div>

      {filtered.length === 0 ? (
        <div className="border border-gray-200 rounded-md p-4 text-xs text-gray-500 bg-gray-50">
          {packages.length === 0 ? emptyMessage : "No packages match the current filter."}
        </div>
      ) : (
        <>
          {/* Mobile stacked list */}
          <div className="sm:hidden border border-gray-200 rounded-md divide-y divide-gray-200 bg-white">
            {visible.map((p, idx) => {
              const ver = formatPackageVersion(p);
              return (
                <div
                  key={`${p.name}-${ver}-${p.arch ?? ""}-${idx}`}
                  className="p-3 space-y-1.5 text-xs"
                >
                  <div className="flex items-start justify-between gap-2">
                    <div className="min-w-0">
                      <div className="font-mono font-medium text-gray-900 break-all">{p.name}</div>
                      <div className="font-mono text-[11px] text-gray-600 break-all">
                        {ver}
                        {p.arch ? ` · ${p.arch}` : ""}
                      </div>
                    </div>
                    <SourceBadge source={p.source} />
                  </div>
                  <div className="flex items-center justify-between gap-2 pt-0.5">
                    {p.checksum ? (
                      <button
                        type="button"
                        onClick={() => copyValue(p.checksum!)}
                        title={p.checksum}
                        className="inline-flex items-center gap-1 font-mono text-[11px] text-gray-500 hover:text-gray-800 truncate"
                      >
                        <Copy className="w-3 h-3 shrink-0" />
                        <span className="truncate">{formatShortHash(p.checksum, 14)}</span>
                      </button>
                    ) : (
                      <span className="font-mono text-[11px] text-gray-400">no checksum</span>
                    )}
                    {onLookupImpact && (
                      <button
                        type="button"
                        onClick={() => onLookupImpact(p.name, p.version)}
                        className="inline-flex items-center gap-0.5 text-[11px] font-medium text-blue-600 hover:text-blue-700 shrink-0"
                      >
                        Impact
                        <ArrowUpRight className="w-3 h-3" />
                      </button>
                    )}
                  </div>
                </div>
              );
            })}
          </div>

          {/* Desktop table */}
          <div className="hidden sm:block border border-gray-200 rounded-md overflow-x-auto bg-white">
            <table className="w-full text-xs">
              <thead className="bg-gray-50 text-gray-500 text-[11px] uppercase">
                <tr>
                  <th className="text-left px-3 py-2 font-medium">Package</th>
                  <th className="text-left px-3 py-2 font-medium">Version</th>
                  <th className="text-left px-3 py-2 font-medium">Arch</th>
                  <th className="text-left px-3 py-2 font-medium">Source</th>
                  <th className="text-left px-3 py-2 font-medium">Checksum</th>
                  {onLookupImpact && <th className="text-right px-3 py-2 font-medium">Lookup</th>}
                </tr>
              </thead>
              <tbody className="divide-y divide-gray-200">
                {visible.map((p, idx) => {
                  const ver = formatPackageVersion(p);
                  return (
                    <tr key={`${p.name}-${ver}-${p.arch ?? ""}-${idx}`} className="hover:bg-gray-50">
                      <td className="px-3 py-2 font-mono font-medium text-gray-900">{p.name}</td>
                      <td className="px-3 py-2 font-mono text-gray-700">{ver}</td>
                      <td className="px-3 py-2 font-mono text-gray-500">{p.arch ?? "—"}</td>
                      <td className="px-3 py-2">
                        <SourceBadge source={p.source} />
                      </td>
                      <td className="px-3 py-2 font-mono text-[11px] text-gray-500">
                        {p.checksum ? (
                          <button
                            type="button"
                            onClick={() => copyValue(p.checksum!)}
                            title={p.checksum}
                            className="inline-flex items-center gap-1 hover:text-gray-900"
                          >
                            <span>{formatShortHash(p.checksum, 14)}</span>
                            <Copy className="w-3 h-3 opacity-60" />
                          </button>
                        ) : (
                          "—"
                        )}
                      </td>
                      {onLookupImpact && (
                        <td className="px-3 py-2 text-right">
                          <button
                            type="button"
                            onClick={() => onLookupImpact(p.name, p.version)}
                            className="inline-flex items-center gap-0.5 font-medium text-blue-600 hover:text-blue-700"
                          >
                            Impact
                            <ArrowUpRight className="w-3 h-3" />
                          </button>
                        </td>
                      )}
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>

          {filtered.length > visible.length && (
            <div className="flex items-center justify-between text-xs text-gray-500 pt-1">
              <span>
                Showing {visible.length} of {filtered.length} matching packages
              </span>
              <button
                type="button"
                onClick={() => setShowAll(true)}
                className="font-medium text-blue-600 hover:text-blue-700"
              >
                Show all {filtered.length}
              </button>
            </div>
          )}
        </>
      )}
    </div>
  );
}

export function SourceBadge({ source }: { source: InstalledPackageSource }) {
  if (source === "internal") {
    return (
      <span className="inline-flex items-center px-1.5 py-0.5 rounded font-mono text-[10px] bg-blue-50 text-blue-700 border border-blue-200">
        internal
      </span>
    );
  }
  return (
    <span className="inline-flex items-center px-1.5 py-0.5 rounded font-mono text-[10px] bg-gray-100 text-gray-600 border border-gray-200">
      external
    </span>
  );
}
