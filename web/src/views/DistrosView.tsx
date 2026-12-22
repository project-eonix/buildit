import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { ArrowLeft, ArrowRight, Copy, ExternalLink, Plus, Search } from "lucide-react";
import { api, buildTagRepoPath, formatBytes, formatTimestamp, toAbsoluteUrl } from "../api";
import { BuildsTable } from "../components/BuildsTable";
import { Modal } from "../components/Modal";
import { PageTabs } from "../components/PageTabs";
import { isTypingTarget, useEscape, useSlashFocus } from "../hooks/useKeyboardShortcuts";
import type { DistrosTab } from "../routing";
import type {
  BuildRecord,
  DistroProfileDto,
  PackageSummary,
  TagPackageRecord,
  TagRecord,
  TagRepoResponse,
  TargetRecord,
} from "../types";

export function DistrosView({
  profiles,
  tags,
  targets,
  packages,
  builds,
  activeTab,
  selectedTag,
  selectedTarget,
  onChangeTab,
  onSelectTag,
  onSelectTarget,
  onSelectPackage,
  onSelectBuild,
  onOpenBuild,
  onSubmitForTarget,
  onRefresh,
  onNotify,
}: {
  profiles: DistroProfileDto[];
  tags: TagRecord[];
  targets: TargetRecord[];
  packages: PackageSummary[];
  builds: BuildRecord[];
  activeTab: DistrosTab;
  selectedTag: string | null;
  selectedTarget: string | null;
  onChangeTab: (tab: DistrosTab) => void;
  onSelectTag: (name: string | null) => void;
  onSelectTarget: (name: string | null) => void;
  onSelectPackage: (name: string) => void;
  onSelectBuild: (b: BuildRecord) => void;
  onOpenBuild?: (buildId: string) => void;
  onSubmitForTarget: (targetName: string) => void;
  onRefresh: () => void;
  onNotify: (m: string) => void;
}) {
  const [search, setSearch] = useState("");
  const [distroFilter, setDistroFilter] = useState("");
  const searchInputRef = useRef<HTMLInputElement | null>(null);

  // Modals: create target | create tag | import profile
  const [modalKind, setModalKind] = useState<"target" | "tag" | "profile" | null>(null);

  // Import YAML profile state
  const [yaml, setYaml] = useState("");
  const [saving, setSaving] = useState(false);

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

  // Tag detail state
  const [tagPkgs, setTagPkgs] = useState<TagPackageRecord[]>([]);
  const [tagPkgsLoading, setTagPkgsLoading] = useState(false);
  const [tagRepo, setTagRepo] = useState<TagRepoResponse | null>(null);
  const [tagRepoLoading, setTagRepoLoading] = useState(false);
  const [tagRepoSearch, setTagRepoSearch] = useState("");
  const [tagRepoArch, setTagRepoArch] = useState("");
  const [showRepoMetadata, setShowRepoMetadata] = useState(false);
  const [tagAddPkg, setTagAddPkg] = useState("");
  const [detailStateFilter, setDetailStateFilter] = useState("");
  const [includeScratch, setIncludeScratch] = useState(true);

  const isDetailOpen = Boolean(selectedTag || selectedTarget);

  useSlashFocus(searchInputRef, !modalKind && !isDetailOpen);

  useEscape(
    () => {
      if (selectedTag) onSelectTag(null);
      else if (selectedTarget) onSelectTarget(null);
    },
    isDetailOpen && !modalKind,
    { ignoreWhenDialogOpen: true }
  );

  useEffect(() => {
    setSearch("");
    setDetailStateFilter("");
    setIncludeScratch(true);
  }, [activeTab, selectedTag, selectedTarget]);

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

  useEffect(() => {
    if (packages.length > 0 && !packages.some((p) => p.name === tagAddPkg)) {
      setTagAddPkg(packages[0].name);
    }
  }, [packages, tagAddPkg]);

  const openContextualModal = useCallback(() => {
    if (activeTab === "targets") setModalKind("target");
    else if (activeTab === "tags") setModalKind("tag");
    else setModalKind("profile");
  }, [activeTab]);

  // `n` shortcut opens the contextual create modal
  useEffect(() => {
    if (isDetailOpen || modalKind) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key !== "n" || e.metaKey || e.ctrlKey || e.altKey) return;
      if (isTypingTarget(e.target)) return;
      if (document.querySelector('[role="dialog"]')) return;
      e.preventDefault();
      openContextualModal();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [isDetailOpen, modalKind, openContextualModal]);

  const loadTagPackages = useCallback(async (tag: string) => {
    setTagPkgsLoading(true);
    try {
      const rows = await api.tagPackages(tag);
      setTagPkgs(rows);
    } catch (err) {
      setTagPkgs([]);
      onNotify((err as Error).message);
    } finally {
      setTagPkgsLoading(false);
    }
  }, [onNotify]);

  const loadTagRepo = useCallback(async (tag: string) => {
    setTagRepoLoading(true);
    try {
      const data = await api.tagRepo(tag);
      setTagRepo(data);
    } catch {
      setTagRepo(null);
    } finally {
      setTagRepoLoading(false);
    }
  }, []);

  useEffect(() => {
    if (!selectedTag) {
      setTagPkgs([]);
      setTagRepo(null);
      setTagRepoSearch("");
      setTagRepoArch("");
      setShowRepoMetadata(false);
      return;
    }
    loadTagPackages(selectedTag);
    loadTagRepo(selectedTag);
  }, [selectedTag, loadTagPackages, loadTagRepo]);

  useEffect(() => {
    if (!selectedTag) return;
    api
      .tagRepo(selectedTag)
      .then(setTagRepo)
      .catch(() => {});
  }, [selectedTag, builds.length]);

  const copyText = async (text: string) => {
    try {
      await navigator.clipboard.writeText(text);
      onNotify("Copied to clipboard");
    } catch {
      onNotify("Clipboard unavailable");
    }
  };

  const importYaml = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!yaml.trim()) return;
    setSaving(true);
    try {
      const dto = await api.importProfile(yaml);
      setYaml("");
      setModalKind(null);
      onNotify(`Imported profile ${dto.id}`);
      onRefresh();
    } catch (err) {
      onNotify((err as Error).message);
    } finally {
      setSaving(false);
    }
  };

  const createTag = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!tagName.trim() || !tagDistro) return;
    setSaving(true);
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
      setModalKind(null);
      onNotify(`Saved tag ${created.name}`);
      onRefresh();
    } catch (err) {
      onNotify((err as Error).message);
    } finally {
      setSaving(false);
    }
  };

  const createTarget = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!targetName.trim() || !targetDistro || !targetBuildTag.trim() || !targetDestTag.trim()) {
      return;
    }
    setSaving(true);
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
      setModalKind(null);
      onNotify(`Saved target ${created.name}`);
      onRefresh();
    } catch (err) {
      onNotify((err as Error).message);
    } finally {
      setSaving(false);
    }
  };

  const handleToggleTagPkg = async (
    tag: string,
    pkgName: string,
    owner: string,
    blocked: boolean
  ) => {
    try {
      await api.addTagPackage(tag, {
        package_name: pkgName,
        owner: owner || "admin",
        blocked,
      });
      onNotify(blocked ? `Blocked ${pkgName} in ${tag}` : `Allowed ${pkgName} in ${tag}`);
      onRefresh();
      await loadTagPackages(tag);
    } catch (err) {
      onNotify((err as Error).message);
    }
  };

  const distroTagsForTarget = tags.filter((t) => t.distro_profile_id === targetDistro);

  const buildCountsByTarget = useMemo(() => {
    const map = new Map<string, { total: number; ok: number }>();
    for (const b of builds) {
      const cur = map.get(b.target_name) ?? { total: 0, ok: 0 };
      cur.total += 1;
      if (b.state === "succeeded") cur.ok += 1;
      map.set(b.target_name, cur);
    }
    return map;
  }, [builds]);

  const buildCountsByTag = useMemo(() => {
    const map = new Map<string, number>();
    for (const b of builds) {
      for (const tg of b.tags) {
        map.set(tg, (map.get(tg) ?? 0) + 1);
      }
    }
    return map;
  }, [builds]);

  const filteredTargets = useMemo(() => {
    const q = search.trim().toLowerCase();
    return targets.filter((tg) => {
      if (distroFilter && tg.distro_profile_id !== distroFilter) return false;
      if (q) {
        const hay = [
          tg.name,
          tg.distro_profile_id,
          tg.build_tag,
          tg.dest_tag,
          tg.enabled_arches.join(" "),
        ]
          .join(" ")
          .toLowerCase();
        if (!hay.includes(q)) return false;
      }
      return true;
    });
  }, [targets, search, distroFilter]);

  const filteredTags = useMemo(() => {
    const q = search.trim().toLowerCase();
    return tags.filter((t) => {
      if (distroFilter && t.distro_profile_id !== distroFilter) return false;
      if (q) {
        const hay = [t.name, t.distro_profile_id, t.description, t.parent_tags.join(" ")]
          .join(" ")
          .toLowerCase();
        if (!hay.includes(q)) return false;
      }
      return true;
    });
  }, [tags, search, distroFilter]);

  const filteredProfiles = useMemo(() => {
    const q = search.trim().toLowerCase();
    return profiles.filter((p) => {
      if (distroFilter && p.id !== distroFilter) return false;
      if (q) {
        const hay = [p.id, p.display_name, p.family, p.arches.join(" ")]
          .join(" ")
          .toLowerCase();
        if (!hay.includes(q)) return false;
      }
      return true;
    });
  }, [profiles, search, distroFilter]);

  const modals = (
    <>
      {modalKind === "target" && (
        <Modal
          title="Create Target"
          subtitle="A target pairs a buildroot tag with a destination release tag and allowed architectures."
          onClose={() => setModalKind(null)}
        >
          <form onSubmit={createTarget} className="space-y-3.5">
            <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
              <label className="block text-xs font-medium text-gray-700">
                Target Name *
                <input
                  value={targetName}
                  onChange={(e) => setTargetName(e.target.value)}
                  placeholder="e.g. distro-release"
                  className="mt-1 w-full border border-gray-200 rounded-md px-3 py-2 text-xs font-mono bg-white"
                  required
                />
              </label>
              <label className="block text-xs font-medium text-gray-700">
                Distro Profile *
                <select
                  value={targetDistro}
                  onChange={(e) => setTargetDistro(e.target.value)}
                  className="mt-1 w-full border border-gray-200 rounded-md px-2.5 py-2 text-xs font-mono bg-white"
                  required
                >
                  {profiles.length === 0 && <option value="">No profiles</option>}
                  {profiles.map((p) => (
                    <option key={p.id} value={p.id}>
                      {p.id}
                    </option>
                  ))}
                </select>
              </label>
            </div>
            <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
              <label className="block text-xs font-medium text-gray-700">
                Build Tag *
                <input
                  list="buildit-target-tags"
                  value={targetBuildTag}
                  onChange={(e) => setTargetBuildTag(e.target.value)}
                  placeholder="build tag"
                  className="mt-1 w-full border border-gray-200 rounded-md px-3 py-2 text-xs font-mono bg-white"
                  required
                />
              </label>
              <label className="block text-xs font-medium text-gray-700">
                Destination Tag *
                <input
                  list="buildit-target-tags"
                  value={targetDestTag}
                  onChange={(e) => setTargetDestTag(e.target.value)}
                  placeholder="dest tag"
                  className="mt-1 w-full border border-gray-200 rounded-md px-3 py-2 text-xs font-mono bg-white"
                  required
                />
              </label>
              <datalist id="buildit-target-tags">
                {distroTagsForTarget.map((t) => (
                  <option key={t.id} value={t.name} />
                ))}
              </datalist>
            </div>
            <label className="block text-xs font-medium text-gray-700">
              Enabled Architectures (optional)
              <input
                value={targetArches}
                onChange={(e) => setTargetArches(e.target.value)}
                placeholder="comma-separated; blank = profile default"
                className="mt-1 w-full border border-gray-200 rounded-md px-3 py-2 text-xs font-mono bg-white"
              />
            </label>
            <div className="flex flex-col-reverse sm:flex-row sm:justify-end gap-2 pt-2 border-t border-gray-100">
              <button
                type="button"
                onClick={() => setModalKind(null)}
                className="min-h-[38px] px-3.5 py-1.5 rounded-md border border-gray-200 text-xs font-medium text-gray-700 hover:bg-gray-50"
              >
                Cancel
              </button>
              <button
                type="submit"
                disabled={saving || !targetDistro}
                className="min-h-[38px] px-4 py-1.5 rounded-md bg-blue-600 text-white text-xs font-medium hover:bg-blue-700 disabled:opacity-60"
              >
                {saving ? "Saving..." : "Create Target"}
              </button>
            </div>
          </form>
        </Modal>
      )}

      {modalKind === "tag" && (
        <Modal
          title="Create Tag"
          subtitle="Tags group builds and form inheritance chains for buildroots and repositories."
          onClose={() => setModalKind(null)}
        >
          <form onSubmit={createTag} className="space-y-3.5">
            <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
              <label className="block text-xs font-medium text-gray-700">
                Tag Name *
                <input
                  value={tagName}
                  onChange={(e) => setTagName(e.target.value)}
                  placeholder="e.g. distro-build"
                  className="mt-1 w-full border border-gray-200 rounded-md px-3 py-2 text-xs font-mono bg-white"
                  required
                />
              </label>
              <label className="block text-xs font-medium text-gray-700">
                Distro Profile *
                <select
                  value={tagDistro}
                  onChange={(e) => setTagDistro(e.target.value)}
                  className="mt-1 w-full border border-gray-200 rounded-md px-2.5 py-2 text-xs font-mono bg-white"
                  required
                >
                  {profiles.length === 0 && <option value="">No profiles</option>}
                  {profiles.map((p) => (
                    <option key={p.id} value={p.id}>
                      {p.id}
                    </option>
                  ))}
                </select>
              </label>
            </div>
            <label className="block text-xs font-medium text-gray-700">
              Parent Tags (optional)
              <input
                value={tagParents}
                onChange={(e) => setTagParents(e.target.value)}
                placeholder="comma-separated parent tag names"
                className="mt-1 w-full border border-gray-200 rounded-md px-3 py-2 text-xs font-mono bg-white"
              />
            </label>
            <label className="block text-xs font-medium text-gray-700">
              Description (optional)
              <input
                value={tagDescription}
                onChange={(e) => setTagDescription(e.target.value)}
                placeholder="Purpose of this tag"
                className="mt-1 w-full border border-gray-200 rounded-md px-3 py-2 text-xs bg-white"
              />
            </label>
            <div className="flex flex-col-reverse sm:flex-row sm:justify-end gap-2 pt-2 border-t border-gray-100">
              <button
                type="button"
                onClick={() => setModalKind(null)}
                className="min-h-[38px] px-3.5 py-1.5 rounded-md border border-gray-200 text-xs font-medium text-gray-700 hover:bg-gray-50"
              >
                Cancel
              </button>
              <button
                type="submit"
                disabled={saving || !tagDistro}
                className="min-h-[38px] px-4 py-1.5 rounded-md bg-blue-600 text-white text-xs font-medium hover:bg-blue-700 disabled:opacity-60"
              >
                {saving ? "Saving..." : "Create Tag"}
              </button>
            </div>
          </form>
        </Modal>
      )}

      {modalKind === "profile" && (
        <Modal
          title="Import Custom Distro Profile"
          subtitle="Paste declarative DistroProfile YAML (see profiles/example-custom.yaml)."
          size="lg"
          onClose={() => setModalKind(null)}
        >
          <form onSubmit={importYaml} className="space-y-3.5">
            <textarea
              value={yaml}
              onChange={(e) => setYaml(e.target.value)}
              rows={10}
              placeholder="Paste declarative DistroProfile YAML..."
              className="w-full border border-gray-200 rounded-md p-3 font-mono text-xs bg-gray-50"
              required
            />
            <div className="flex flex-col-reverse sm:flex-row sm:justify-end gap-2 pt-2 border-t border-gray-100">
              <button
                type="button"
                onClick={() => setModalKind(null)}
                className="min-h-[38px] px-3.5 py-1.5 rounded-md border border-gray-200 text-xs font-medium text-gray-700 hover:bg-gray-50"
              >
                Cancel
              </button>
              <button
                type="submit"
                disabled={saving || !yaml.trim()}
                className="min-h-[38px] px-4 py-1.5 rounded-md bg-blue-600 text-white text-xs font-medium hover:bg-blue-700 disabled:opacity-60"
              >
                {saving ? "Validating..." : "Validate & Import"}
              </button>
            </div>
          </form>
        </Modal>
      )}
    </>
  );

  // ---- Tag Detail View (Koji taginfo style) ----
  if (selectedTag) {
    const tag = tags.find((t) => t.name === selectedTag) ?? null;
    const childTags = tags.filter(
      (t) => t.parent_tags.includes(selectedTag) || t.base_tag === selectedTag
    );
    const linkedTargets = targets.filter(
      (tg) => tg.build_tag === selectedTag || tg.dest_tag === selectedTag
    );
    const tagBuilds = builds.filter((b) => b.tags.includes(selectedTag));
    const stateOptions = Array.from(new Set(tagBuilds.map((b) => b.state))).sort();
    const filteredTagBuilds = tagBuilds.filter((b) => {
      if (!includeScratch && b.is_scratch) return false;
      if (detailStateFilter && b.state !== detailStateFilter) return false;
      return true;
    });
    const repoPath = tag ? buildTagRepoPath(tag.distro_profile_id, tag.name) : null;
    const fullRepoUrl = repoPath ? toAbsoluteUrl(repoPath) : null;
    const mirrorlistPath = repoPath ? `${repoPath}mirrorlist` : null;
    const repoPackages = tagRepo?.packages ?? [];
    const repoMetadataFiles = tagRepo?.metadata_files ?? [];
    const repoArches = Array.from(
      new Set(repoPackages.map((p) => p.arch).filter(Boolean))
    ).sort();
    const filteredRepoPackages = repoPackages.filter((p) => {
      if (tagRepoArch && p.arch !== tagRepoArch) return false;
      const q = tagRepoSearch.trim().toLowerCase();
      if (q) {
        const hay = [p.filename, p.path, p.nvr ?? "", p.package_name ?? "", p.arch]
          .join(" ")
          .toLowerCase();
        if (!hay.includes(q)) return false;
      }
      return true;
    });

    return (
      <div className="space-y-5">
        <div className="flex flex-col sm:flex-row sm:items-center sm:justify-between gap-3 pb-3 border-b border-gray-200">
          <div className="min-w-0 space-y-1">
            <button
              type="button"
              onClick={() => onSelectTag(null)}
              className="inline-flex items-center gap-1.5 text-xs font-medium text-gray-500 hover:text-gray-900"
            >
              <ArrowLeft className="w-3.5 h-3.5" />
              <span>Tags</span>
              <kbd className="kbd-hint hidden sm:inline-flex ml-1">Esc</kbd>
            </button>
            <div className="flex flex-wrap items-center gap-2">
              <h2 className="font-mono text-lg font-semibold text-gray-900 break-all">
                {selectedTag}
              </h2>
              {tag?.is_side_tag && (
                <span className="font-mono text-[10px] px-1.5 py-0.5 rounded bg-blue-50 text-blue-700 border border-blue-200">
                  side-tag
                </span>
              )}
              {tag?.locked && (
                <span className="font-mono text-[10px] px-1.5 py-0.5 rounded bg-amber-50 text-amber-700 border border-amber-200">
                  locked
                </span>
              )}
              {tag?.archived && (
                <span className="font-mono text-[10px] px-1.5 py-0.5 rounded bg-gray-100 text-gray-600 border border-gray-200">
                  archived
                </span>
              )}
            </div>
            {tag?.description && <p className="text-xs text-gray-500">{tag.description}</p>}
          </div>
        </div>

        {/* Summary & Inheritance */}
        {tag ? (
          <section className="border border-gray-200 rounded-lg bg-white overflow-hidden">
            <div className="px-4 sm:px-5 py-3 border-b border-gray-200 text-xs font-semibold text-gray-900">
              Tag Summary & Inheritance
            </div>
            <dl className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-3 divide-y sm:divide-y-0 sm:gap-px bg-gray-100 text-xs">
              <div className="bg-white p-4 space-y-1">
                <dt className="text-gray-500">Distro Profile</dt>
                <dd className="font-mono text-gray-900">{tag.distro_profile_id}</dd>
              </div>
              <div className="bg-white p-4 space-y-1.5">
                <dt className="text-gray-500">Parent Tags</dt>
                <dd className="flex flex-wrap gap-1.5">
                  {tag.parent_tags.length > 0 ? (
                    tag.parent_tags.map((pt) => (
                      <button
                        key={pt}
                        type="button"
                        onClick={() => onSelectTag(pt)}
                        className="font-mono text-[11px] px-2 py-0.5 rounded bg-gray-50 border border-gray-200 text-blue-600 hover:border-blue-300"
                      >
                        {pt}
                      </button>
                    ))
                  ) : (
                    <span className="font-mono text-gray-400">root (none)</span>
                  )}
                </dd>
              </div>
              <div className="bg-white p-4 space-y-1.5">
                <dt className="text-gray-500">Child / Derived Tags</dt>
                <dd className="flex flex-wrap gap-1.5">
                  {childTags.length > 0 ? (
                    childTags.map((ct) => (
                      <button
                        key={ct.id}
                        type="button"
                        onClick={() => onSelectTag(ct.name)}
                        className="font-mono text-[11px] px-2 py-0.5 rounded bg-gray-50 border border-gray-200 text-blue-600 hover:border-blue-300"
                      >
                        {ct.name}
                      </button>
                    ))
                  ) : (
                    <span className="font-mono text-gray-400">none</span>
                  )}
                </dd>
              </div>
            </dl>
            {repoPath && fullRepoUrl && (
              <div className="px-4 sm:px-5 py-3 border-t border-gray-200 bg-gray-50 flex flex-col sm:flex-row sm:items-center justify-between gap-2 text-xs">
                <div className="min-w-0 flex flex-wrap items-center gap-x-2 gap-y-1">
                  <span className="text-gray-500">Repository URL:</span>
                  <a
                    href={repoPath}
                    target="_blank"
                    rel="noreferrer"
                    className="font-mono text-blue-600 hover:text-blue-700 hover:underline break-all inline-flex items-center gap-1"
                  >
                    <span>{fullRepoUrl}</span>
                    <ExternalLink className="w-3 h-3 shrink-0" />
                  </a>
                </div>
                <div className="flex flex-wrap items-center gap-2 shrink-0">
                  <button
                    type="button"
                    onClick={() => copyText(fullRepoUrl)}
                    className="inline-flex items-center gap-1 px-2.5 py-1 rounded border border-gray-200 bg-white text-gray-700 hover:bg-gray-50 font-medium"
                  >
                    <Copy className="w-3 h-3" />
                    Copy URL
                  </button>
                  {mirrorlistPath && (
                    <a
                      href={mirrorlistPath}
                      target="_blank"
                      rel="noreferrer"
                      className="inline-flex items-center gap-1 px-2.5 py-1 rounded border border-gray-200 bg-white text-gray-700 hover:bg-gray-50 font-medium"
                    >
                      mirrorlist
                      <ExternalLink className="w-3 h-3" />
                    </a>
                  )}
                </div>
              </div>
            )}
            {linkedTargets.length > 0 && (
              <div className="px-4 sm:px-5 py-3 border-t border-gray-200 flex flex-wrap items-center gap-2 text-xs">
                <span className="text-gray-500">Used by targets:</span>
                {linkedTargets.map((tg) => (
                  <button
                    key={tg.id}
                    type="button"
                    onClick={() => onSelectTarget(tg.name)}
                    className="font-mono text-[11px] px-2 py-0.5 rounded bg-gray-50 border border-gray-200 text-gray-800 hover:border-blue-300 hover:text-blue-700"
                  >
                    {tg.name}{" "}
                    <span className="text-gray-400">
                      ({tg.build_tag === selectedTag && tg.dest_tag === selectedTag
                        ? "build+dest"
                        : tg.build_tag === selectedTag
                          ? "build"
                          : "dest"})
                    </span>
                  </button>
                ))}
              </div>
            )}
          </section>
        ) : (
          <div className="p-4 border border-amber-200 bg-amber-50 rounded-lg text-xs text-amber-800">
            Tag <span className="font-mono">{selectedTag}</span> was not found in the current tag
            list.
          </div>
        )}

        {/* Published Repo Packages */}
        <section className="border border-gray-200 rounded-lg bg-white overflow-hidden">
          <div className="px-4 sm:px-5 py-3 border-b border-gray-200 flex flex-col sm:flex-row sm:items-center justify-between gap-2.5">
            <div className="flex flex-wrap items-center gap-2">
              <h3 className="text-xs font-semibold text-gray-900">
                Published Repo Packages ({filteredRepoPackages.length}
                {filteredRepoPackages.length !== repoPackages.length
                  ? ` of ${repoPackages.length}`
                  : ""}
                )
              </h3>
              {tagRepo && tagRepo.total_size_bytes > 0 && (
                <span className="font-mono text-[11px] text-gray-500">
                  {formatBytes(tagRepo.total_size_bytes)}
                </span>
              )}
            </div>
            <div className="flex flex-wrap items-center gap-2">
              {repoPackages.length > 0 && (
                <input
                  value={tagRepoSearch}
                  onChange={(e) => setTagRepoSearch(e.target.value)}
                  placeholder="Filter repo files..."
                  aria-label="Filter published repo packages"
                  className="min-h-[32px] border border-gray-200 rounded-md px-2.5 py-1 text-xs font-mono bg-white w-44"
                />
              )}
              {repoArches.length > 1 && (
                <select
                  aria-label="Filter repo packages by arch"
                  value={tagRepoArch}
                  onChange={(e) => setTagRepoArch(e.target.value)}
                  className="min-h-[32px] border border-gray-200 rounded-md px-2 py-1 text-xs font-mono bg-white"
                >
                  <option value="">All arches</option>
                  {repoArches.map((a) => (
                    <option key={a} value={a}>
                      {a}
                    </option>
                  ))}
                </select>
              )}
              {repoMetadataFiles.length > 0 && (
                <button
                  type="button"
                  onClick={() => setShowRepoMetadata((v) => !v)}
                  className="min-h-[32px] px-2.5 py-1 rounded border border-gray-200 bg-white text-xs text-gray-700 hover:bg-gray-50"
                >
                  {showRepoMetadata
                    ? "Hide metadata"
                    : `Metadata (${repoMetadataFiles.length})`}
                </button>
              )}
            </div>
          </div>
          {tagRepoLoading && !tagRepo ? (
            <div className="p-4 text-xs text-gray-400">Loading repository packages...</div>
          ) : filteredRepoPackages.length === 0 ? (
            <div className="p-4 text-xs text-gray-500">
              {repoPackages.length === 0
                ? "No published packages in this tag repository yet."
                : "No published packages match the current filter."}
            </div>
          ) : (
            <div className="divide-y divide-gray-200">
              {filteredRepoPackages.map((pkg) => {
                const fullPkgUrl = toAbsoluteUrl(pkg.download_url);
                return (
                  <div
                    key={pkg.path}
                    className="px-4 sm:px-5 py-3 flex flex-col sm:flex-row sm:items-center justify-between gap-2.5 text-xs"
                  >
                    <div className="min-w-0 space-y-1">
                      <div className="flex flex-wrap items-center gap-1.5">
                        <span className="font-mono font-medium text-gray-900 break-all">
                          {pkg.filename}
                        </span>
                        {pkg.arch && (
                          <span className="font-mono text-[10px] px-1.5 py-0.5 rounded bg-gray-100 text-gray-600">
                            {pkg.arch}
                          </span>
                        )}
                        <span className="font-sans text-[10px] px-1.5 py-0.5 rounded bg-gray-100 text-gray-600">
                          {pkg.kind}
                        </span>
                        {pkg.signed && (
                          <span className="font-sans text-[10px] px-1.5 py-0.5 rounded bg-emerald-50 text-emerald-700 border border-emerald-200">
                            signed
                          </span>
                        )}
                      </div>
                      <div className="font-mono text-[11px] text-gray-500 flex flex-wrap items-center gap-x-2 gap-y-0.5">
                        <span>{pkg.path}</span>
                        {pkg.size_bytes !== null && <span>· {formatBytes(pkg.size_bytes)}</span>}
                        {pkg.nvr &&
                          (pkg.build_id && onOpenBuild ? (
                            <>
                              <span>·</span>
                              <button
                                type="button"
                                onClick={() => onOpenBuild(pkg.build_id!)}
                                className="text-blue-600 hover:text-blue-700 hover:underline"
                              >
                                {pkg.nvr}
                              </button>
                            </>
                          ) : (
                            <span>· {pkg.nvr}</span>
                          ))}
                      </div>
                      <div className="font-mono text-[11px] break-all">
                        <a
                          href={pkg.download_url}
                          className="text-blue-600 hover:text-blue-700 hover:underline"
                        >
                          {fullPkgUrl}
                        </a>
                      </div>
                    </div>
                    <div className="flex items-center gap-2 shrink-0">
                      <button
                        type="button"
                        onClick={() => copyText(fullPkgUrl)}
                        className="inline-flex items-center gap-1 px-2.5 py-1 rounded border border-gray-200 bg-white text-gray-700 hover:bg-gray-50 font-medium"
                      >
                        <Copy className="w-3 h-3" />
                        Copy URL
                      </button>
                      <a
                        href={pkg.download_url}
                        download={pkg.filename}
                        className="px-2.5 py-1 rounded bg-blue-600 text-white hover:bg-blue-700 font-medium"
                      >
                        Download
                      </a>
                    </div>
                  </div>
                );
              })}
            </div>
          )}
          {showRepoMetadata && repoMetadataFiles.length > 0 && (
            <div className="border-t border-gray-200 bg-gray-50 px-4 sm:px-5 py-3 space-y-2">
              <div className="text-[11px] font-semibold uppercase tracking-wide text-gray-500">
                Repository Metadata Files ({repoMetadataFiles.length})
              </div>
              <div className="space-y-1.5">
                {repoMetadataFiles.map((m) => {
                  const fullMetaUrl = toAbsoluteUrl(m.download_url);
                  return (
                    <div
                      key={m.path}
                      className="flex flex-col sm:flex-row sm:items-center justify-between gap-2 text-xs"
                    >
                      <div className="min-w-0 font-mono text-[11px] break-all">
                        <a
                          href={m.download_url}
                          target="_blank"
                          rel="noreferrer"
                          className="text-blue-600 hover:text-blue-700 hover:underline"
                        >
                          {fullMetaUrl}
                        </a>
                        {m.size_bytes !== null && (
                          <span className="ml-2 text-gray-500">
                            ({formatBytes(m.size_bytes)})
                          </span>
                        )}
                      </div>
                      <button
                        type="button"
                        onClick={() => copyText(fullMetaUrl)}
                        className="inline-flex items-center gap-1 self-start sm:self-auto shrink-0 px-2 py-0.5 rounded border border-gray-200 bg-white text-[11px] text-gray-700 hover:bg-gray-50"
                      >
                        <Copy className="w-3 h-3" />
                        Copy
                      </button>
                    </div>
                  );
                })}
              </div>
            </div>
          )}
        </section>

        {/* Allowed / Blocked Packages in Tag */}
        <section className="border border-gray-200 rounded-lg bg-white overflow-hidden">
          <div className="px-4 sm:px-5 py-3 border-b border-gray-200 flex flex-col sm:flex-row sm:items-center sm:justify-between gap-2.5">
            <h3 className="text-xs font-semibold text-gray-900">
              Packages in Tag ({tagPkgs.length})
            </h3>
            {packages.length > 0 && (
              <div className="flex flex-wrap items-center gap-2">
                <select
                  aria-label="Select package to allow in tag"
                  value={tagAddPkg}
                  onChange={(e) => setTagAddPkg(e.target.value)}
                  className="min-h-[34px] border border-gray-200 rounded-md px-2.5 py-1 text-xs font-mono bg-white flex-1 sm:flex-initial"
                >
                  {packages.map((p) => (
                    <option key={p.id} value={p.name}>
                      {p.name}
                    </option>
                  ))}
                </select>
                <button
                  type="button"
                  onClick={() => {
                    const pkgObj = packages.find((p) => p.name === tagAddPkg);
                    handleToggleTagPkg(selectedTag, tagAddPkg, pkgObj?.owner || "admin", false);
                  }}
                  disabled={!tagAddPkg}
                  className="min-h-[34px] px-3 py-1 rounded-md border border-gray-200 bg-white text-xs font-medium text-gray-700 hover:bg-gray-50 disabled:opacity-60"
                >
                  Allow Package
                </button>
              </div>
            )}
          </div>
          {tagPkgsLoading && tagPkgs.length === 0 ? (
            <div className="p-4 text-xs text-gray-400">Loading packages...</div>
          ) : tagPkgs.length === 0 ? (
            <div className="p-4 text-xs text-gray-500">
              No packages explicitly bound to this tag yet.
            </div>
          ) : (
            <div className="divide-y divide-gray-200">
              {tagPkgs.map((tp) => (
                <div
                  key={`${tp.tag_name}-${tp.package_name}`}
                  className="px-4 sm:px-5 py-3 flex flex-col sm:flex-row sm:items-center justify-between gap-2 text-xs"
                >
                  <div className="flex flex-wrap items-center gap-2 min-w-0">
                    <button
                      type="button"
                      onClick={() => onSelectPackage(tp.package_name)}
                      className="font-mono font-semibold text-blue-600 hover:text-blue-700 hover:underline break-all text-left"
                    >
                      {tp.package_name}
                    </button>
                    <span
                      className={`font-mono text-[10px] px-1.5 py-0.5 rounded border ${
                        tp.blocked
                          ? "bg-rose-50 text-rose-700 border-rose-200"
                          : "bg-emerald-50 text-emerald-700 border-emerald-200"
                      }`}
                    >
                      {tp.blocked ? "blocked" : "allowed"}
                    </span>
                    <span className="font-mono text-[11px] text-gray-500">owner: {tp.owner}</span>
                  </div>
                  <div className="flex items-center gap-3 shrink-0">
                    <span className="font-mono text-[11px] text-gray-400">
                      {formatTimestamp(tp.added_at)}
                    </span>
                    <button
                      type="button"
                      onClick={() =>
                        handleToggleTagPkg(selectedTag, tp.package_name, tp.owner, !tp.blocked)
                      }
                      className="min-h-[32px] px-2.5 py-1 rounded border border-gray-200 text-xs font-medium text-gray-700 hover:bg-gray-50"
                    >
                      {tp.blocked ? "Unblock" : "Block"}
                    </button>
                  </div>
                </div>
              ))}
            </div>
          )}
        </section>

        {/* Tagged Builds */}
        <section className="space-y-3">
          <div className="flex flex-col sm:flex-row sm:items-center justify-between gap-2">
            <h3 className="text-sm font-semibold text-gray-900">
              Tagged Builds ({filteredTagBuilds.length}
              {filteredTagBuilds.length !== tagBuilds.length ? ` of ${tagBuilds.length}` : ""})
            </h3>
            <div className="flex flex-wrap items-center gap-2">
              {stateOptions.length > 1 && (
                <select
                  aria-label="Filter tagged builds by state"
                  value={detailStateFilter}
                  onChange={(e) => setDetailStateFilter(e.target.value)}
                  className="min-h-[34px] border border-gray-200 rounded-md px-2.5 py-1 text-xs font-mono bg-white"
                >
                  <option value="">All states</option>
                  {stateOptions.map((st) => (
                    <option key={st} value={st}>
                      {st}
                    </option>
                  ))}
                </select>
              )}
              <label className="inline-flex items-center gap-1.5 text-xs text-gray-600 px-2 py-1">
                <input
                  type="checkbox"
                  checked={includeScratch}
                  onChange={(e) => setIncludeScratch(e.target.checked)}
                />
                Include scratch
              </label>
            </div>
          </div>

          <BuildsTable
            builds={filteredTagBuilds}
            tags={tags}
            emptyMessage="No builds are currently tagged here."
            onSelectBuild={onSelectBuild}
            onSelectPackage={onSelectPackage}
            onSelectTarget={onSelectTarget}
            onSelectTag={(t) => onSelectTag(t)}
            onRefresh={onRefresh}
            onNotify={onNotify}
          />
        </section>

        {modals}
      </div>
    );
  }

  // ---- Target Detail View ----
  if (selectedTarget) {
    const target = targets.find((tg) => tg.name === selectedTarget) ?? null;
    const targetBuilds = builds.filter((b) => b.target_name === selectedTarget);
    const stateOptions = Array.from(new Set(targetBuilds.map((b) => b.state))).sort();
    const filteredTargetBuilds = targetBuilds.filter((b) => {
      if (!includeScratch && b.is_scratch) return false;
      if (detailStateFilter && b.state !== detailStateFilter) return false;
      return true;
    });
    const succeededCount = targetBuilds.filter((b) => b.state === "succeeded").length;

    return (
      <div className="space-y-5">
        <div className="flex flex-col sm:flex-row sm:items-center sm:justify-between gap-3 pb-3 border-b border-gray-200">
          <div className="min-w-0 space-y-1">
            <button
              type="button"
              onClick={() => onSelectTarget(null)}
              className="inline-flex items-center gap-1.5 text-xs font-medium text-gray-500 hover:text-gray-900"
            >
              <ArrowLeft className="w-3.5 h-3.5" />
              <span>Targets</span>
              <kbd className="kbd-hint hidden sm:inline-flex ml-1">Esc</kbd>
            </button>
            <div className="flex flex-wrap items-center gap-2">
              <h2 className="font-mono text-lg font-semibold text-gray-900 break-all">
                {selectedTarget}
              </h2>
              <span className="font-mono text-[11px] px-2 py-0.5 rounded bg-gray-100 text-gray-600">
                {succeededCount}/{targetBuilds.length} succeeded
              </span>
            </div>
          </div>

          <button
            type="button"
            onClick={() => onSubmitForTarget(selectedTarget)}
            className="w-full sm:w-auto min-h-[38px] inline-flex items-center justify-center gap-1.5 px-3.5 py-1.5 rounded-md bg-blue-600 text-white text-xs font-medium hover:bg-blue-700 shrink-0"
          >
            <Plus className="w-3.5 h-3.5" />
            Submit Build
          </button>
        </div>

        {target ? (
          <section className="border border-gray-200 rounded-lg bg-white overflow-hidden">
            <div className="px-4 sm:px-5 py-3 border-b border-gray-200 text-xs font-semibold text-gray-900">
              Target Configuration
            </div>
            <dl className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-4 divide-y sm:divide-y-0 sm:gap-px bg-gray-100 text-xs">
              <div className="bg-white p-4 space-y-1">
                <dt className="text-gray-500">Distro Profile</dt>
                <dd className="font-mono text-gray-900">{target.distro_profile_id}</dd>
              </div>
              <div className="bg-white p-4 space-y-1">
                <dt className="text-gray-500">Build Tag</dt>
                <dd>
                  <button
                    type="button"
                    onClick={() => onSelectTag(target.build_tag)}
                    className="font-mono text-blue-600 hover:text-blue-700 hover:underline break-all text-left"
                  >
                    {target.build_tag}
                  </button>
                </dd>
              </div>
              <div className="bg-white p-4 space-y-1">
                <dt className="text-gray-500">Destination Tag</dt>
                <dd>
                  <button
                    type="button"
                    onClick={() => onSelectTag(target.dest_tag)}
                    className="font-mono text-blue-600 hover:text-blue-700 hover:underline break-all text-left"
                  >
                    {target.dest_tag}
                  </button>
                </dd>
              </div>
              <div className="bg-white p-4 space-y-1">
                <dt className="text-gray-500">Enabled Arches</dt>
                <dd className="font-mono text-gray-900">
                  {target.enabled_arches.length ? target.enabled_arches.join(", ") : "profile default"}
                </dd>
              </div>
            </dl>
          </section>
        ) : (
          <div className="p-4 border border-amber-200 bg-amber-50 rounded-lg text-xs text-amber-800">
            Target <span className="font-mono">{selectedTarget}</span> was not found.
          </div>
        )}

        <section className="space-y-3">
          <div className="flex flex-col sm:flex-row sm:items-center justify-between gap-2">
            <h3 className="text-sm font-semibold text-gray-900">
              Builds ({filteredTargetBuilds.length}
              {filteredTargetBuilds.length !== targetBuilds.length ? ` of ${targetBuilds.length}` : ""})
            </h3>
            <div className="flex flex-wrap items-center gap-2">
              {stateOptions.length > 1 && (
                <select
                  aria-label="Filter target builds by state"
                  value={detailStateFilter}
                  onChange={(e) => setDetailStateFilter(e.target.value)}
                  className="min-h-[34px] border border-gray-200 rounded-md px-2.5 py-1 text-xs font-mono bg-white"
                >
                  <option value="">All states</option>
                  {stateOptions.map((st) => (
                    <option key={st} value={st}>
                      {st}
                    </option>
                  ))}
                </select>
              )}
              <label className="inline-flex items-center gap-1.5 text-xs text-gray-600 px-2 py-1">
                <input
                  type="checkbox"
                  checked={includeScratch}
                  onChange={(e) => setIncludeScratch(e.target.checked)}
                />
                Include scratch
              </label>
            </div>
          </div>

          <BuildsTable
            builds={filteredTargetBuilds}
            tags={tags}
            showTarget={false}
            emptyMessage="No builds have used this target yet."
            onSelectBuild={onSelectBuild}
            onSelectPackage={onSelectPackage}
            onSelectTag={onSelectTag}
            onRefresh={onRefresh}
            onNotify={onNotify}
          />
        </section>

        {modals}
      </div>
    );
  }

  // ---- Main Tabbed View (Targets | Tags | Profiles) ----
  const primaryActionLabel =
    activeTab === "targets"
      ? "Create Target"
      : activeTab === "tags"
        ? "Create Tag"
        : "Import Profile";

  return (
    <div className="space-y-5">
      <PageTabs
        ariaLabel="Distros, tags, and targets sections"
        active={activeTab}
        onChange={onChangeTab}
        tabs={[
          { key: "targets", label: "Targets", count: targets.length },
          { key: "tags", label: "Tags", count: tags.length },
          { key: "profiles", label: "Profiles", count: profiles.length },
        ]}
        actions={
          <button
            type="button"
            onClick={openContextualModal}
            className="w-full sm:w-auto min-h-[38px] inline-flex items-center justify-center gap-1.5 px-3.5 py-1.5 rounded-md bg-blue-600 text-white text-xs font-medium hover:bg-blue-700"
          >
            <Plus className="w-3.5 h-3.5" />
            <span>{primaryActionLabel}</span>
            <kbd className="hidden md:inline-flex items-center justify-center px-1 h-4 rounded text-[10px] font-mono bg-blue-500/50 text-white border border-blue-400/50">
              n
            </kbd>
          </button>
        }
      />

      {/* Filter bar */}
      <div className="grid grid-cols-1 sm:grid-cols-3 gap-2.5">
        <div className="relative sm:col-span-2">
          <Search className="w-3.5 h-3.5 text-gray-400 absolute left-2.5 top-1/2 -translate-y-1/2 pointer-events-none" />
          <input
            ref={searchInputRef}
            value={search}
            onChange={(e) => setSearch(e.target.value)}
            placeholder={
              activeTab === "targets"
                ? "Search targets, build tags, or dest tags..."
                : activeTab === "tags"
                  ? "Search tags, parent tags, or description..."
                  : "Search distro profiles..."
            }
            className="w-full min-h-[38px] pl-8 pr-9 py-1.5 text-xs border border-gray-200 rounded-md bg-white"
          />
          <kbd className="kbd-hint hidden md:inline-flex absolute right-2 top-1/2 -translate-y-1/2 pointer-events-none">
            /
          </kbd>
        </div>
        <select
          aria-label="Filter by distro profile"
          value={distroFilter}
          onChange={(e) => setDistroFilter(e.target.value)}
          className="min-h-[38px] border border-gray-200 rounded-md px-2.5 py-1.5 text-xs bg-white font-mono"
        >
          <option value="">All distros</option>
          {profiles.map((p) => (
            <option key={p.id} value={p.id}>
              {p.id}
            </option>
          ))}
        </select>
      </div>

      {/* Targets tab */}
      {activeTab === "targets" && (
        <section
          role="tabpanel"
          aria-label="Targets list"
          className="border border-gray-200 rounded-lg overflow-hidden bg-white"
        >
          {filteredTargets.length === 0 ? (
            <div className="p-6 text-center text-xs text-gray-500">
              {targets.length === 0
                ? "No targets configured yet. Click Create Target or run buildit create-target."
                : "No targets match the current filter."}
            </div>
          ) : (
            <>
              {/* Mobile cards */}
              <div className="md:hidden divide-y divide-gray-200">
                {filteredTargets.map((tg) => {
                  const counts = buildCountsByTarget.get(tg.name) ?? { total: 0, ok: 0 };
                  return (
                    <div key={tg.id} className="p-4 space-y-2 text-xs">
                      <div className="flex items-start justify-between gap-2">
                        <button
                          type="button"
                          onClick={() => onSelectTarget(tg.name)}
                          className="font-mono text-sm font-semibold text-blue-600 hover:text-blue-700 text-left break-all"
                        >
                          {tg.name}
                        </button>
                        <span className="font-mono text-gray-600 shrink-0">
                          {counts.ok}/{counts.total} ok
                        </span>
                      </div>
                      <div className="flex flex-wrap items-center gap-1.5 font-mono text-[11px]">
                        <button
                          type="button"
                          onClick={() => onSelectTag(tg.build_tag)}
                          className="px-1.5 py-0.5 rounded bg-gray-50 border border-gray-200 text-gray-700 hover:border-blue-300 hover:text-blue-700"
                        >
                          {tg.build_tag}
                        </button>
                        <ArrowRight className="w-3 h-3 text-gray-400" />
                        <button
                          type="button"
                          onClick={() => onSelectTag(tg.dest_tag)}
                          className="px-1.5 py-0.5 rounded bg-gray-50 border border-gray-200 text-gray-700 hover:border-blue-300 hover:text-blue-700"
                        >
                          {tg.dest_tag}
                        </button>
                      </div>
                      <div className="font-mono text-[11px] text-gray-500">
                        {tg.distro_profile_id} · {tg.enabled_arches.join(", ") || "profile default"}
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
                      <th className="text-left px-5 py-2.5 font-medium">Target</th>
                      <th className="text-left px-4 py-2.5 font-medium">Distro</th>
                      <th className="text-left px-4 py-2.5 font-medium">Build → Dest Tag</th>
                      <th className="text-left px-4 py-2.5 font-medium">Arches</th>
                      <th className="text-right px-5 py-2.5 font-medium">Builds</th>
                    </tr>
                  </thead>
                  <tbody className="divide-y divide-gray-200">
                    {filteredTargets.map((tg) => {
                      const counts = buildCountsByTarget.get(tg.name) ?? { total: 0, ok: 0 };
                      return (
                        <tr key={tg.id} className="hover:bg-gray-50">
                          <td className="px-5 py-3">
                            <button
                              type="button"
                              onClick={() => onSelectTarget(tg.name)}
                              className="font-mono text-xs font-semibold text-blue-600 hover:text-blue-700 hover:underline text-left"
                            >
                              {tg.name}
                            </button>
                          </td>
                          <td className="px-4 py-3 font-mono text-xs text-gray-600">
                            {tg.distro_profile_id}
                          </td>
                          <td className="px-4 py-3">
                            <div className="inline-flex items-center gap-1.5 font-mono text-[11px]">
                              <button
                                type="button"
                                onClick={() => onSelectTag(tg.build_tag)}
                                className="px-1.5 py-0.5 rounded bg-gray-50 border border-gray-200 text-gray-700 hover:border-blue-300 hover:text-blue-700"
                              >
                                {tg.build_tag}
                              </button>
                              <ArrowRight className="w-3 h-3 text-gray-400" />
                              <button
                                type="button"
                                onClick={() => onSelectTag(tg.dest_tag)}
                                className="px-1.5 py-0.5 rounded bg-gray-50 border border-gray-200 text-gray-700 hover:border-blue-300 hover:text-blue-700"
                              >
                                {tg.dest_tag}
                              </button>
                            </div>
                          </td>
                          <td className="px-4 py-3 font-mono text-xs text-gray-600">
                            {tg.enabled_arches.join(", ") || "—"}
                          </td>
                          <td className="px-5 py-3 text-right font-mono text-xs text-gray-700 whitespace-nowrap">
                            <button
                              type="button"
                              onClick={() => onSelectTarget(tg.name)}
                              className="hover:text-blue-600"
                            >
                              {counts.ok}/{counts.total} →
                            </button>
                          </td>
                        </tr>
                      );
                    })}
                  </tbody>
                </table>
              </div>
            </>
          )}
        </section>
      )}

      {/* Tags tab */}
      {activeTab === "tags" && (
        <section
          role="tabpanel"
          aria-label="Tags list"
          className="border border-gray-200 rounded-lg overflow-hidden bg-white"
        >
          {filteredTags.length === 0 ? (
            <div className="p-6 text-center text-xs text-gray-500">
              {tags.length === 0
                ? "No tags configured yet. Click Create Tag or run buildit create-tag."
                : "No tags match the current filter."}
            </div>
          ) : (
            <>
              {/* Mobile cards */}
              <div className="md:hidden divide-y divide-gray-200">
                {filteredTags.map((t) => (
                  <div key={t.id} className="p-4 space-y-2 text-xs">
                    <div className="flex items-start justify-between gap-2">
                      <div className="min-w-0">
                        <div className="flex flex-wrap items-center gap-1.5">
                          <button
                            type="button"
                            onClick={() => onSelectTag(t.name)}
                            className="font-mono text-sm font-semibold text-blue-600 hover:text-blue-700 text-left break-all"
                          >
                            {t.name}
                          </button>
                          {t.is_side_tag && (
                            <span className="font-mono text-[10px] px-1.5 py-0.5 rounded bg-blue-50 text-blue-700 border border-blue-200">
                              side-tag
                            </span>
                          )}
                          {t.locked && (
                            <span className="font-mono text-[10px] px-1.5 py-0.5 rounded bg-amber-50 text-amber-700 border border-amber-200">
                              locked
                            </span>
                          )}
                        </div>
                        {t.description && <div className="text-gray-500 mt-0.5">{t.description}</div>}
                      </div>
                      <span className="font-mono text-gray-600 shrink-0">
                        {buildCountsByTag.get(t.name) ?? 0} builds
                      </span>
                    </div>
                    <div className="flex flex-wrap items-center justify-between gap-2 font-mono text-[11px] text-gray-500">
                      <span>
                        {t.distro_profile_id} ·{" "}
                        {t.parent_tags.length ? `parents: ${t.parent_tags.join(", ")}` : "root"}
                      </span>
                      <a
                        href={buildTagRepoPath(t.distro_profile_id, t.name)}
                        target="_blank"
                        rel="noreferrer"
                        className="inline-flex items-center gap-1 text-blue-600 hover:text-blue-700 hover:underline"
                      >
                        <span>Repo</span>
                        <ExternalLink className="w-3 h-3 shrink-0" />
                      </a>
                    </div>
                  </div>
                ))}
              </div>

              {/* Desktop table */}
              <div className="hidden md:block overflow-x-auto">
                <table className="w-full text-sm">
                  <thead className="bg-gray-50 text-gray-500 text-xs uppercase">
                    <tr>
                      <th className="text-left px-5 py-2.5 font-medium">Tag</th>
                      <th className="text-left px-4 py-2.5 font-medium">Distro</th>
                      <th className="text-left px-4 py-2.5 font-medium">Parent Tags</th>
                      <th className="text-left px-4 py-2.5 font-medium">Flags</th>
                      <th className="text-left px-4 py-2.5 font-medium">Repo</th>
                      <th className="text-right px-5 py-2.5 font-medium">Builds</th>
                    </tr>
                  </thead>
                  <tbody className="divide-y divide-gray-200">
                    {filteredTags.map((t) => (
                      <tr key={t.id} className="hover:bg-gray-50">
                        <td className="px-5 py-3">
                          <button
                            type="button"
                            onClick={() => onSelectTag(t.name)}
                            className="font-mono text-xs font-semibold text-blue-600 hover:text-blue-700 hover:underline text-left"
                          >
                            {t.name}
                          </button>
                          {t.description && (
                            <div className="text-[11px] text-gray-500 mt-0.5">{t.description}</div>
                          )}
                        </td>
                        <td className="px-4 py-3 font-mono text-xs text-gray-600">
                          {t.distro_profile_id}
                        </td>
                        <td className="px-4 py-3">
                          {t.parent_tags.length > 0 ? (
                            <div className="flex flex-wrap gap-1">
                              {t.parent_tags.map((pt) => (
                                <button
                                  key={pt}
                                  type="button"
                                  onClick={() => onSelectTag(pt)}
                                  className="font-mono text-[11px] px-1.5 py-0.5 rounded bg-gray-50 border border-gray-200 text-gray-700 hover:border-blue-300 hover:text-blue-700"
                                >
                                  {pt}
                                </button>
                              ))}
                            </div>
                          ) : (
                            <span className="font-mono text-xs text-gray-400">root</span>
                          )}
                        </td>
                        <td className="px-4 py-3">
                          <div className="flex flex-wrap gap-1">
                            {t.is_side_tag && (
                              <span className="font-mono text-[10px] px-1.5 py-0.5 rounded bg-blue-50 text-blue-700 border border-blue-200">
                                side-tag
                              </span>
                            )}
                            {t.locked && (
                              <span className="font-mono text-[10px] px-1.5 py-0.5 rounded bg-amber-50 text-amber-700 border border-amber-200">
                                locked
                              </span>
                            )}
                            {t.archived && (
                              <span className="font-mono text-[10px] px-1.5 py-0.5 rounded bg-gray-100 text-gray-600 border border-gray-200">
                                archived
                              </span>
                            )}
                            {!t.is_side_tag && !t.locked && !t.archived && (
                              <span className="text-xs text-gray-400">—</span>
                            )}
                          </div>
                        </td>
                        <td className="px-4 py-3 whitespace-nowrap">
                          <a
                            href={buildTagRepoPath(t.distro_profile_id, t.name)}
                            target="_blank"
                            rel="noreferrer"
                            className="inline-flex items-center gap-1 font-mono text-xs text-blue-600 hover:text-blue-700 hover:underline"
                          >
                            <span>Browse</span>
                            <ExternalLink className="w-3 h-3 shrink-0" />
                          </a>
                        </td>
                        <td className="px-5 py-3 text-right font-mono text-xs text-gray-700 whitespace-nowrap">
                          <button
                            type="button"
                            onClick={() => onSelectTag(t.name)}
                            className="hover:text-blue-600"
                          >
                            {buildCountsByTag.get(t.name) ?? 0} →
                          </button>
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            </>
          )}
        </section>
      )}

      {/* Profiles tab */}
      {activeTab === "profiles" && (
        <div role="tabpanel" aria-label="Distro profiles">
          {filteredProfiles.length === 0 ? (
            <div className="p-6 text-center text-xs text-gray-500 border border-gray-200 rounded-lg bg-white">
              {profiles.length === 0
                ? "No distro profiles loaded. Click Import Profile to add one."
                : "No profiles match the current filter."}
            </div>
          ) : (
            <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-3 gap-4">
              {filteredProfiles.map((p) => (
                <div
                  key={p.id}
                  className="border border-gray-200 rounded-lg p-4 sm:p-5 bg-white space-y-2.5 min-w-0"
                >
                  <div className="flex items-center justify-between gap-2">
                    <span className="font-semibold text-sm text-gray-900 truncate">
                      {p.display_name}
                    </span>
                    <span className="text-[11px] font-mono px-2 py-0.5 rounded bg-gray-100 text-gray-700 shrink-0">
                      {p.family}
                    </span>
                  </div>
                  <div className="text-xs text-gray-500 font-mono">
                    id: {p.id} · mode: {p.buildroot.mode}
                  </div>
                  <div className="text-xs text-gray-500 font-mono">
                    arches: {p.arches.join(", ")}
                  </div>
                  <div className="space-y-1 pt-1.5 border-t border-gray-100">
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
          )}
        </div>
      )}

      {modals}
    </div>
  );
}
