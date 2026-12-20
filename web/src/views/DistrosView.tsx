import { useEffect, useState } from "react";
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

  // Create Tag form state
  const [tagName, setTagName] = useState("");
  const [tagDistro, setTagDistro] = useState("");
  const [tagParents, setTagParents] = useState("");
  const [tagDescription, setTagDescription] = useState("");

  // Create Target form state
  const [targetName, setTargetName] = useState("");
  const [targetDistro, setTargetDistro] = useState("");
  const [targetBuildTag, setTargetBuildTag] = useState("");
  const [targetDestTag, setTargetDestTag] = useState("");
  const [targetArches, setTargetArches] = useState("");

  useEffect(() => {
    if (profiles.length > 0) {
      if (!tagDistro || !profiles.some((p) => p.id === tagDistro)) {
        setTagDistro(profiles[0].id);
      }
      if (!targetDistro || !profiles.some((p) => p.id === targetDistro)) {
        setTargetDistro(profiles[0].id);
      }
    }
  }, [profiles, tagDistro, targetDistro]);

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

  const createTag = async () => {
    if (!tagName.trim() || !tagDistro) return;
    try {
      const parentTags = tagParents
        .split(",")
        .map((s) => s.trim())
        .filter(Boolean);
      const created = await api.createTag({
        name: tagName.trim(),
        distro_profile_id: tagDistro,
        parent_tags: parentTags,
        locked: false,
        description: tagDescription.trim(),
      });
      setTagName("");
      setTagParents("");
      setTagDescription("");
      onNotify(`Saved tag ${created.name}`);
      onRefresh();
    } catch (e) {
      onNotify((e as Error).message);
    }
  };

  const createTarget = async () => {
    if (!targetName.trim() || !targetDistro || !targetBuildTag.trim() || !targetDestTag.trim()) {
      return;
    }
    try {
      const enabledArches = targetArches
        .split(",")
        .map((s) => s.trim())
        .filter(Boolean);
      const created = await api.createTarget({
        name: targetName.trim(),
        distro_profile_id: targetDistro,
        build_tag: targetBuildTag.trim(),
        dest_tag: targetDestTag.trim(),
        enabled_arches: enabledArches,
      });
      setTargetName("");
      setTargetBuildTag("");
      setTargetDestTag("");
      setTargetArches("");
      onNotify(`Saved target ${created.name}`);
      onRefresh();
    } catch (e) {
      onNotify((e as Error).message);
    }
  };

  const distroTagsForTarget = tags.filter((t) => t.distro_profile_id === targetDistro);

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
        <div className="border border-gray-200 rounded-lg overflow-hidden bg-white flex flex-col">
          <div className="px-4 sm:px-5 py-3 border-b border-gray-200 text-sm font-semibold">
            Tags ({tags.length})
          </div>
          <div className="p-4 border-b border-gray-200 bg-gray-50 space-y-2">
            <div className="grid grid-cols-1 sm:grid-cols-2 gap-2">
              <input
                value={tagName}
                onChange={(e) => setTagName(e.target.value)}
                placeholder="Tag name (e.g. distro-build)"
                className="border border-gray-200 rounded-md px-2.5 py-1.5 text-xs font-mono bg-white"
              />
              <select
                value={tagDistro}
                onChange={(e) => setTagDistro(e.target.value)}
                className="border border-gray-200 rounded-md px-2.5 py-1.5 text-xs font-mono bg-white"
              >
                {profiles.length === 0 && <option value="">No profiles</option>}
                {profiles.map((p) => (
                  <option key={p.id} value={p.id}>
                    {p.id}
                  </option>
                ))}
              </select>
            </div>
            <div className="grid grid-cols-1 sm:grid-cols-2 gap-2">
              <input
                value={tagParents}
                onChange={(e) => setTagParents(e.target.value)}
                placeholder="Parent tags (comma-separated, optional)"
                className="border border-gray-200 rounded-md px-2.5 py-1.5 text-xs font-mono bg-white"
              />
              <input
                value={tagDescription}
                onChange={(e) => setTagDescription(e.target.value)}
                placeholder="Description (optional)"
                className="border border-gray-200 rounded-md px-2.5 py-1.5 text-xs bg-white"
              />
            </div>
            <button
              type="button"
              onClick={createTag}
              disabled={!tagName.trim() || !tagDistro}
              className="px-3 py-1.5 rounded-md bg-blue-600 text-white text-xs font-medium hover:bg-blue-700 disabled:opacity-60"
            >
              Create Tag
            </button>
          </div>
          <div className="divide-y divide-gray-200">
            {tags.length === 0 ? (
              <div className="px-4 sm:px-5 py-4 text-xs text-gray-500">
                No tags configured yet. Create a tag above or via <code>buildit create-tag</code>.
              </div>
            ) : (
              tags.map((t) => (
                <div
                  key={t.id}
                  className="px-4 sm:px-5 py-2.5 flex flex-col sm:flex-row sm:items-center justify-between gap-1 text-xs"
                >
                  <div className="min-w-0">
                    <div className="font-mono font-medium text-gray-900 break-all">
                      {t.name}{" "}
                      <span className="text-[10px] font-normal text-gray-400">
                        ({t.distro_profile_id})
                      </span>
                    </div>
                    {t.description && <div className="text-gray-500">{t.description}</div>}
                  </div>
                  <span className="text-gray-500 font-mono shrink-0">
                    {t.parent_tags.length ? `← ${t.parent_tags.join(", ")}` : "root"}
                  </span>
                </div>
              ))
            )}
          </div>
        </div>

        <div className="border border-gray-200 rounded-lg overflow-hidden bg-white flex flex-col">
          <div className="px-4 sm:px-5 py-3 border-b border-gray-200 text-sm font-semibold">
            Targets ({targets.length})
          </div>
          <div className="p-4 border-b border-gray-200 bg-gray-50 space-y-2">
            <div className="grid grid-cols-1 sm:grid-cols-2 gap-2">
              <input
                value={targetName}
                onChange={(e) => setTargetName(e.target.value)}
                placeholder="Target name (e.g. distro-release)"
                className="border border-gray-200 rounded-md px-2.5 py-1.5 text-xs font-mono bg-white"
              />
              <select
                value={targetDistro}
                onChange={(e) => setTargetDistro(e.target.value)}
                className="border border-gray-200 rounded-md px-2.5 py-1.5 text-xs font-mono bg-white"
              >
                {profiles.length === 0 && <option value="">No profiles</option>}
                {profiles.map((p) => (
                  <option key={p.id} value={p.id}>
                    {p.id}
                  </option>
                ))}
              </select>
            </div>
            <div className="grid grid-cols-1 sm:grid-cols-2 gap-2">
              <input
                list="buildit-target-tags"
                value={targetBuildTag}
                onChange={(e) => setTargetBuildTag(e.target.value)}
                placeholder="Build tag"
                className="border border-gray-200 rounded-md px-2.5 py-1.5 text-xs font-mono bg-white"
              />
              <input
                list="buildit-target-tags"
                value={targetDestTag}
                onChange={(e) => setTargetDestTag(e.target.value)}
                placeholder="Destination tag"
                className="border border-gray-200 rounded-md px-2.5 py-1.5 text-xs font-mono bg-white"
              />
              <datalist id="buildit-target-tags">
                {distroTagsForTarget.map((t) => (
                  <option key={t.id} value={t.name} />
                ))}
              </datalist>
            </div>
            <div className="flex flex-col sm:flex-row gap-2">
              <input
                value={targetArches}
                onChange={(e) => setTargetArches(e.target.value)}
                placeholder="Arches (comma-separated; blank = profile default)"
                className="border border-gray-200 rounded-md px-2.5 py-1.5 text-xs font-mono bg-white flex-1"
              />
              <button
                type="button"
                onClick={createTarget}
                disabled={
                  !targetName.trim() ||
                  !targetDistro ||
                  !targetBuildTag.trim() ||
                  !targetDestTag.trim()
                }
                className="px-3 py-1.5 rounded-md bg-blue-600 text-white text-xs font-medium hover:bg-blue-700 disabled:opacity-60 shrink-0"
              >
                Create Target
              </button>
            </div>
          </div>
          <div className="divide-y divide-gray-200">
            {targets.length === 0 ? (
              <div className="px-4 sm:px-5 py-4 text-xs text-gray-500">
                No targets configured yet. Create a target above or via{" "}
                <code>buildit create-target</code>.
              </div>
            ) : (
              targets.map((tg) => (
                <div key={tg.id} className="px-4 sm:px-5 py-2.5 text-xs space-y-0.5">
                  <div className="font-mono font-medium text-gray-900 break-all">{tg.name}</div>
                  <div className="text-gray-500 font-mono break-all">
                    {tg.build_tag} → {tg.dest_tag} ({tg.enabled_arches.join(", ")})
                  </div>
                </div>
              ))
            )}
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
