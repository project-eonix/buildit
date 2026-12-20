import { useEffect, useState } from "react";
import { api } from "../api";
import type {
  ChainBuildRecord,
  MassRebuildRecord,
  MirrorRecord,
  SideTagSummary,
  TagRecord,
  TargetRecord,
} from "../types";

export function OrchestrationView({
  tags,
  targets,
  sideTags,
  chains,
  massRebuilds,
  mirrors,
  onRefresh,
  onNotify,
}: {
  tags: TagRecord[];
  targets: TargetRecord[];
  sideTags: SideTagSummary[];
  chains: ChainBuildRecord[];
  massRebuilds: MassRebuildRecord[];
  mirrors: MirrorRecord[];
  onRefresh: () => void;
  onNotify: (m: string) => void;
}) {
  const [baseTag, setBaseTag] = useState("");
  const [sideTagName, setSideTagName] = useState("");
  const [mrName, setMrName] = useState("");
  const [mrTarget, setMrTarget] = useState("");
  const [mirrorName, setMirrorName] = useState("");
  const [mirrorRegion, setMirrorRegion] = useState("");
  const [mirrorUrl, setMirrorUrl] = useState("");
  const [mirrorSyncMode, setMirrorSyncMode] = useState("pull");

  useEffect(() => {
    if (tags.length > 0 && !tags.some((t) => t.name === baseTag)) {
      setBaseTag(tags[0].name);
    }
  }, [tags, baseTag]);

  useEffect(() => {
    if (targets.length > 0 && !targets.some((t) => t.name === mrTarget)) {
      setMrTarget(targets[0].name);
    }
  }, [targets, mrTarget]);

  return (
    <div className="space-y-6">
      <div className="border border-gray-200 rounded-lg p-4 sm:p-5 bg-white space-y-3">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <h3 className="text-sm font-semibold">Side-Tags (Isolated Rebuilds & Atomic Merge)</h3>
          <a
            href="/metrics"
            target="_blank"
            rel="noreferrer"
            className="text-xs font-mono text-blue-600 hover:text-blue-700"
          >
            Prometheus /metrics →
          </a>
        </div>
        <div className="flex flex-col sm:flex-row flex-wrap gap-2">
          <select
            value={baseTag}
            onChange={(e) => setBaseTag(e.target.value)}
            className="border border-gray-200 rounded-md px-3 py-1.5 text-xs font-mono bg-white"
          >
            {tags.length === 0 && <option value="">No tags</option>}
            {tags.map((t) => (
              <option key={t.id} value={t.name}>
                {t.name}
              </option>
            ))}
          </select>
          <input
            value={sideTagName}
            onChange={(e) => setSideTagName(e.target.value)}
            placeholder="optional custom side-tag name"
            className="border border-gray-200 rounded-md px-3 py-1.5 text-xs font-mono sm:w-56"
          />
          <button
            type="button"
            disabled={!baseTag}
            onClick={async () => {
              try {
                await api.createSideTag({
                  base_tag: baseTag,
                  ...(sideTagName.trim() ? { name: sideTagName.trim() } : {}),
                });
                setSideTagName("");
                onNotify(`Created side-tag from ${baseTag}`);
                onRefresh();
              } catch (err) {
                onNotify((err as Error).message);
              }
            }}
            className="px-3 py-1.5 rounded-md bg-blue-600 text-white text-xs font-medium hover:bg-blue-700 disabled:opacity-60"
          >
            Create Side-Tag
          </button>
        </div>
        <div className="divide-y divide-gray-200 border border-gray-200 rounded-md">
          {sideTags.length === 0 ? (
            <div className="p-3 text-xs text-gray-500">No side-tags created yet.</div>
          ) : (
            sideTags.map((st) => (
              <div
                key={st.id}
                className="p-3 flex flex-col sm:flex-row sm:items-center justify-between gap-2 text-xs"
              >
                <div className="min-w-0">
                  <span className="font-mono font-medium break-all">{st.name}</span>
                  <span className="block sm:inline sm:ml-2 text-gray-500">
                    base: {st.base_tag} · {st.succeeded_count}/{st.build_count} builds
                  </span>
                </div>
                {st.archived ? (
                  <span className="px-2 py-0.5 rounded bg-gray-100 text-gray-600 self-start sm:self-auto">
                    merged/archived
                  </span>
                ) : (
                  <button
                    type="button"
                    onClick={async () => {
                      try {
                        await api.mergeSideTag(st.name);
                        onNotify(`Merged ${st.name} into ${st.base_tag}`);
                        onRefresh();
                      } catch (err) {
                        onNotify((err as Error).message);
                      }
                    }}
                    className="px-2.5 py-1 rounded border border-blue-200 text-blue-700 bg-blue-50 hover:bg-blue-100 font-medium self-start sm:self-auto"
                  >
                    Merge into {st.base_tag}
                  </button>
                )}
              </div>
            ))
          )}
        </div>
      </div>

      <div className="grid grid-cols-1 lg:grid-cols-2 gap-6">
        <div className="border border-gray-200 rounded-lg p-4 sm:p-5 bg-white space-y-3">
          <h3 className="text-sm font-semibold">Chain Builds (DAG)</h3>
          {chains.length === 0 ? (
            <div className="text-xs text-gray-500">
              No DAG chains submitted yet (POST /api/v1/chains).
            </div>
          ) : (
            chains.map((c) => (
              <div key={c.id} className="border border-gray-200 rounded p-3 text-xs space-y-1">
                <div className="flex justify-between gap-2 font-medium">
                  <span className="break-all">{c.name}</span>
                  <span className="font-mono text-blue-600 shrink-0">{c.state}</span>
                </div>
                <div className="font-mono text-[11px] text-gray-500 break-words">
                  {c.nodes.map((n) => `${n.key}:${n.state}`).join(" → ")}
                </div>
              </div>
            ))
          )}
        </div>

        <div className="border border-gray-200 rounded-lg p-4 sm:p-5 bg-white space-y-3">
          <h3 className="text-sm font-semibold">Mass Rebuilds</h3>
          <div className="flex flex-col sm:flex-row gap-2">
            <input
              value={mrName}
              onChange={(e) => setMrName(e.target.value)}
              placeholder="rebuild name (e.g. openssl-rebuild)"
              className="border border-gray-200 rounded-md px-2.5 py-1.5 text-xs flex-1 min-w-0"
            />
            <select
              value={mrTarget}
              onChange={(e) => setMrTarget(e.target.value)}
              className="border border-gray-200 rounded-md px-2.5 py-1.5 text-xs font-mono bg-white"
            >
              {targets.length === 0 && <option value="">No targets</option>}
              {targets.map((t) => (
                <option key={t.id} value={t.name}>
                  {t.name}
                </option>
              ))}
            </select>
            <button
              type="button"
              disabled={!mrName.trim() || !mrTarget}
              onClick={async () => {
                try {
                  await api.createMassRebuild({
                    name: mrName.trim(),
                    target_name: mrTarget,
                    use_side_tag: true,
                  });
                  setMrName("");
                  onNotify(`Started mass rebuild ${mrName.trim()}`);
                  onRefresh();
                } catch (err) {
                  onNotify((err as Error).message);
                }
              }}
              className="px-3 py-1.5 rounded bg-blue-600 text-white text-xs font-medium hover:bg-blue-700 disabled:opacity-60 shrink-0"
            >
              Start
            </button>
          </div>
          {massRebuilds.length === 0 ? (
            <div className="text-xs text-gray-500">No mass rebuilds started yet.</div>
          ) : (
            massRebuilds.map((m) => (
              <div key={m.id} className="border border-gray-200 rounded p-3 text-xs">
                <div className="flex justify-between gap-2 font-medium">
                  <span className="break-all">{m.name}</span>
                  <span className="font-mono shrink-0">{m.state}</span>
                </div>
                <div className="font-mono text-[11px] text-gray-500 mt-1 break-all">
                  {m.succeeded_packages}/{m.total_packages} ok · {m.failed_packages} failed
                  {m.side_tag ? ` · side-tag: ${m.side_tag}` : ""}
                </div>
              </div>
            ))
          )}
        </div>
      </div>

      <div className="border border-gray-200 rounded-lg p-4 sm:p-5 bg-white space-y-3">
        <h3 className="text-sm font-semibold">Multi-Region Mirrors & CDN</h3>
        <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-5 gap-2">
          <input
            value={mirrorName}
            onChange={(e) => setMirrorName(e.target.value)}
            className="border border-gray-200 rounded-md px-2.5 py-1.5 text-xs"
            placeholder="Mirror name"
          />
          <input
            value={mirrorRegion}
            onChange={(e) => setMirrorRegion(e.target.value)}
            className="border border-gray-200 rounded-md px-2.5 py-1.5 text-xs font-mono"
            placeholder="Region (e.g. us-west)"
          />
          <input
            value={mirrorUrl}
            onChange={(e) => setMirrorUrl(e.target.value)}
            className="border border-gray-200 rounded-md px-2.5 py-1.5 text-xs font-mono"
            placeholder="https://mirror.example.com"
          />
          <select
            value={mirrorSyncMode}
            onChange={(e) => setMirrorSyncMode(e.target.value)}
            className="border border-gray-200 rounded-md px-2.5 py-1.5 text-xs font-mono bg-white"
          >
            <option value="pull">pull</option>
            <option value="push">push</option>
            <option value="cdn">cdn</option>
          </select>
          <button
            type="button"
            disabled={!mirrorName.trim() || !mirrorUrl.trim()}
            onClick={async () => {
              try {
                await api.upsertMirror({
                  name: mirrorName.trim(),
                  region: mirrorRegion.trim() || "default",
                  base_url: mirrorUrl.trim(),
                  sync_mode: mirrorSyncMode,
                });
                setMirrorName("");
                setMirrorRegion("");
                setMirrorUrl("");
                onNotify(`Saved mirror ${mirrorName.trim()}`);
                onRefresh();
              } catch (err) {
                onNotify((err as Error).message);
              }
            }}
            className="px-3 py-1.5 rounded-md bg-blue-600 text-white text-xs font-medium hover:bg-blue-700 disabled:opacity-60"
          >
            Add Mirror
          </button>
        </div>
        <div className="divide-y divide-gray-200 border border-gray-200 rounded-md">
          {mirrors.length === 0 ? (
            <div className="p-3 text-xs text-gray-500">No mirrors configured yet.</div>
          ) : (
            mirrors.map((m) => (
              <div
                key={m.id}
                className="p-3 flex flex-col sm:flex-row sm:items-center justify-between gap-2 text-xs"
              >
                <div className="min-w-0">
                  <span className="font-mono font-medium">{m.name}</span>
                  <span className="block sm:inline sm:ml-2 text-gray-500 break-all">
                    [{m.region}] {m.base_url} · {m.sync_mode} · {m.last_status}
                  </span>
                </div>
                <button
                  type="button"
                  onClick={async () => {
                    try {
                      await api.syncMirror(m.id);
                      onNotify(`Synced mirror ${m.name}`);
                      onRefresh();
                    } catch (err) {
                      onNotify((err as Error).message);
                    }
                  }}
                  className="px-2.5 py-1 rounded border border-gray-200 hover:bg-gray-50 font-medium self-start sm:self-auto shrink-0"
                >
                  Sync Now
                </button>
              </div>
            ))
          )}
        </div>
      </div>
    </div>
  );
}
