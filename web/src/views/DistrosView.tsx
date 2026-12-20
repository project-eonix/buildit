import { useState } from "react";
import { api } from "../api";
import type { DistroProfileDto, TagRecord, TargetRecord } from "../types";

export function DistrosView({
  profiles,
  tags,
  targets,
  onRefresh,
  onNotify,
}: {
  profiles: DistroProfileDto[];
  tags: TagRecord[];
  targets: TargetRecord[];
  onRefresh: () => void;
  onNotify: (m: string) => void;
}) {
  const [yaml, setYaml] = useState("");
  const importYaml = async () => {
    try {
      const dto = await api.importProfile(yaml);
      setYaml("");
      onNotify(`Imported profile ${dto.id}`);
      onRefresh();
    } catch (e) {
      onNotify((e as Error).message);
    }
  };

  return (
    <div className="space-y-6">
      <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-3 gap-4">
        {profiles.map((p) => (
          <div
            key={p.id}
            className="border border-gray-200 rounded-lg p-4 sm:p-5 bg-white space-y-2.5 min-w-0"
          >
            <div className="flex items-center justify-between gap-2">
              <span className="font-semibold text-sm text-gray-900 truncate">{p.display_name}</span>
              <span className="text-[11px] font-mono px-2 py-0.5 rounded bg-gray-100 text-gray-700 shrink-0">
                {p.family}
              </span>
            </div>
            <div className="text-xs text-gray-500 font-mono">
              id: {p.id} · mode: {p.buildroot.mode}
            </div>
            <div className="text-xs text-gray-500 font-mono">arches: {p.arches.join(", ")}</div>
            <div className="space-y-1 pt-1 border-t border-gray-100">
              {p.repositories.map((repo) => (
                <div
                  key={`${repo.name}-${repo.url_template}`}
                  className="text-[11px] text-gray-500 flex items-center justify-between gap-2"
                >
                  <span className="font-mono text-gray-700 truncate" title={repo.url_template}>
                    {repo.name}
                  </span>
                  <span className="font-mono text-[10px] px-1.5 py-0.5 rounded bg-gray-50 border border-gray-200 text-gray-600 shrink-0">
                    {repo.mutability ?? "mutable"}
                  </span>
                </div>
              ))}
            </div>
          </div>
        ))}
      </div>

      <div className="grid grid-cols-1 lg:grid-cols-2 gap-6">
        <div className="border border-gray-200 rounded-lg overflow-hidden bg-white">
          <div className="px-4 sm:px-5 py-3 border-b border-gray-200 text-sm font-semibold">
            Tags ({tags.length})
          </div>
          <div className="divide-y divide-gray-200">
            {tags.map((t) => (
              <div
                key={t.id}
                className="px-4 sm:px-5 py-2.5 flex flex-col sm:flex-row sm:items-center justify-between gap-1 text-xs"
              >
                <div className="min-w-0">
                  <div className="font-mono font-medium text-gray-900 break-all">{t.name}</div>
                  {t.description && <div className="text-gray-500">{t.description}</div>}
                </div>
                <span className="text-gray-500 font-mono shrink-0">
                  {t.parent_tags.length ? `← ${t.parent_tags.join(", ")}` : "root"}
                </span>
              </div>
            ))}
          </div>
        </div>
        <div className="border border-gray-200 rounded-lg overflow-hidden bg-white">
          <div className="px-4 sm:px-5 py-3 border-b border-gray-200 text-sm font-semibold">
            Targets ({targets.length})
          </div>
          <div className="divide-y divide-gray-200">
            {targets.map((tg) => (
              <div key={tg.id} className="px-4 sm:px-5 py-2.5 text-xs space-y-0.5">
                <div className="font-mono font-medium text-gray-900 break-all">{tg.name}</div>
                <div className="text-gray-500 font-mono break-all">
                  {tg.build_tag} → {tg.dest_tag} ({tg.enabled_arches.join(", ")})
                </div>
              </div>
            ))}
          </div>
        </div>
      </div>

      <div className="border border-gray-200 rounded-lg p-4 sm:p-5 bg-white space-y-3">
        <h3 className="text-sm font-semibold">Import Custom Distro Profile (YAML)</h3>
        <textarea
          value={yaml}
          onChange={(e) => setYaml(e.target.value)}
          rows={6}
          placeholder="Paste declarative DistroProfile YAML (see profiles/example-custom.yaml)"
          className="w-full border border-gray-200 rounded-md p-3 font-mono text-xs bg-gray-50"
        />
        <button
          type="button"
          onClick={importYaml}
          disabled={!yaml.trim()}
          className="px-3.5 py-1.5 rounded-md bg-blue-600 text-white text-xs font-medium hover:bg-blue-700 disabled:opacity-60"
        >
          Validate & Import
        </button>
      </div>
    </div>
  );
}
