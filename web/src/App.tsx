import { useCallback, useEffect, useState } from "react";
import {
  Activity,
  Box,
  GitBranch,
  KeyRound,
  Layers,
  Menu,
  Package,
  Plus,
  RefreshCw,
  Server,
  X,
} from "lucide-react";
import { api } from "./api";
import { BuildDetailDrawer } from "./components/BuildDetailDrawer";
import { BuildsView } from "./views/BuildsView";
import { DistrosView } from "./views/DistrosView";
import { EnvCacheView } from "./views/EnvCacheView";
import { OrchestrationView } from "./views/OrchestrationView";
import { OverviewView } from "./views/OverviewView";
import { type ImpactLookupSeed, PackagesView } from "./views/PackagesView";
import { ReposKeysView } from "./views/ReposKeysView";
import { SubmitView } from "./views/SubmitView";
import { WorkersHooksView } from "./views/WorkersHooksView";
import type {
  AuditLogEntry,
  BuildRecord,
  ChainBuildRecord,
  DistroProfileDto,
  EnvImageRecord,
  MassRebuildRecord,
  MirrorRecord,
  OverviewStats,
  PackageSummary,
  PublicKeyMeta,
  RepoSnapshotRecord,
  SideTagSummary,
  TagRecord,
  TargetRecord,
  WebhookRecord,
  WorkerRecord,
} from "./types";

type NavKey =
  | "overview"
  | "packages"
  | "builds"
  | "submit"
  | "orchestration"
  | "distros"
  | "env"
  | "repos"
  | "workers";

const NAV_ITEMS: { key: NavKey; label: string; icon: typeof Activity }[] = [
  { key: "overview", label: "Overview", icon: Activity },
  { key: "packages", label: "Packages & Impact", icon: Box },
  { key: "builds", label: "Builds", icon: Package },
  { key: "submit", label: "Submit Build", icon: Plus },
  { key: "orchestration", label: "Chains & Mirrors", icon: GitBranch },
  { key: "distros", label: "Distros & Targets", icon: Layers },
  { key: "env", label: "Env Cache & Snapshots", icon: RefreshCw },
  { key: "repos", label: "Repos & Keys", icon: KeyRound },
  { key: "workers", label: "Workers & Hooks", icon: Server },
];

export function App() {
  const [nav, setNav] = useState<NavKey>("overview");
  const [mobileNavOpen, setMobileNavOpen] = useState(false);
  const [stats, setStats] = useState<OverviewStats | null>(null);
  const [packages, setPackages] = useState<PackageSummary[]>([]);
  const [builds, setBuilds] = useState<BuildRecord[]>([]);
  const [profiles, setProfiles] = useState<DistroProfileDto[]>([]);
  const [tags, setTags] = useState<TagRecord[]>([]);
  const [targets, setTargets] = useState<TargetRecord[]>([]);
  const [envs, setEnvs] = useState<EnvImageRecord[]>([]);
  const [snapshots, setSnapshots] = useState<RepoSnapshotRecord[]>([]);
  const [workers, setWorkers] = useState<WorkerRecord[]>([]);
  const [keys, setKeys] = useState<PublicKeyMeta[]>([]);
  const [webhooks, setWebhooks] = useState<WebhookRecord[]>([]);
  const [audit, setAudit] = useState<AuditLogEntry[]>([]);
  const [sideTags, setSideTags] = useState<SideTagSummary[]>([]);
  const [chains, setChains] = useState<ChainBuildRecord[]>([]);
  const [massRebuilds, setMassRebuilds] = useState<MassRebuildRecord[]>([]);
  const [mirrors, setMirrors] = useState<MirrorRecord[]>([]);
  const [selectedBuild, setSelectedBuild] = useState<BuildRecord | null>(null);
  const [impactSeed, setImpactSeed] = useState<ImpactLookupSeed | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  const loadAll = useCallback(async () => {
    try {
      const [ov, pkgs, bs, ps, ts, tgs, es, snapsRes, ws, ks, whs, au, sts, chs, mrs, mirs] =
        await Promise.all([
          api.overview(),
          api.packages(),
          api.builds(),
          api.profiles(),
          api.tags(),
          api.targets(),
          api.envImages(),
          api.repoSnapshots().catch(() => ({ snapshots: [] })),
          api.workers(),
          api.keys(),
          api.webhooks(),
          api.audit(),
          api.sideTags(),
          api.chains(),
          api.massRebuilds(),
          api.mirrors(),
        ]);
      setStats(ov);
      setPackages(pkgs);
      setBuilds(bs);
      setProfiles(ps);
      setTags(ts);
      setTargets(tgs);
      setEnvs(es);
      setSnapshots(snapsRes.snapshots ?? []);
      setWorkers(ws);
      setKeys(ks);
      setWebhooks(whs);
      setAudit(au);
      setSideTags(sts);
      setChains(chs);
      setMassRebuilds(mrs);
      setMirrors(mirs);
      setSelectedBuild((prev) => {
        if (!prev) return null;
        return bs.find((b) => b.id === prev.id) ?? prev;
      });
    } catch (e) {
      setNotice((e as Error).message);
    }
  }, []);

  useEffect(() => {
    loadAll();
    const timer = setInterval(loadAll, 3000);
    return () => clearInterval(timer);
  }, [loadAll]);

  useEffect(() => {
    if (!mobileNavOpen) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") setMobileNavOpen(false);
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [mobileNavOpen]);

  const flash = useCallback((msg: string) => {
    setNotice(msg);
  }, []);

  useEffect(() => {
    if (!notice) return;
    const timer = setTimeout(() => setNotice(null), 4000);
    return () => clearTimeout(timer);
  }, [notice]);

  const handleSelectNav = (key: NavKey) => {
    setNav(key);
    setMobileNavOpen(false);
  };

  const handleLookupImpact = (pkgName: string, version?: string) => {
    setImpactSeed({ pkgName, version, nonce: Date.now() });
    setNav("packages");
    setMobileNavOpen(false);
  };

  const activeTitle = NAV_ITEMS.find((i) => i.key === nav)?.label ?? "buildit";
  const onlineWorkers = workers.filter((w) => w.status === "online").length;

  const sidebarContent = (
    <div className="h-full flex flex-col bg-white">
      <div className="h-14 px-5 flex items-center gap-2 border-b border-gray-200 shrink-0">
        <div className="w-6 h-6 rounded-md bg-blue-600 text-white flex items-center justify-center font-mono text-xs font-bold">
          b
        </div>
        <span className="font-semibold tracking-tight text-gray-900">buildit</span>
        {stats?.version && (
          <span className="ml-auto text-[11px] font-mono text-gray-400">v{stats.version}</span>
        )}
        <button
          type="button"
          onClick={() => setMobileNavOpen(false)}
          aria-label="Close navigation"
          className="lg:hidden ml-2 p-1 rounded text-gray-400 hover:text-gray-700"
        >
          <X className="w-4 h-4" />
        </button>
      </div>
      <nav className="p-3 space-y-0.5 flex-1 overflow-y-auto">
        {NAV_ITEMS.map(({ key, label, icon: Icon }) => {
          const active = nav === key;
          return (
            <button
              key={key}
              type="button"
              onClick={() => handleSelectNav(key)}
              className={`w-full flex items-center gap-2.5 px-3 py-2 rounded-md text-sm transition-colors ${
                active
                  ? "bg-blue-50 text-blue-700 font-medium"
                  : "text-gray-600 hover:bg-gray-50 hover:text-gray-900"
              }`}
            >
              <Icon className="w-4 h-4 shrink-0" />
              <span className="truncate">{label}</span>
            </button>
          );
        })}
      </nav>
      <div className="p-4 border-t border-gray-200 text-xs text-gray-500 space-y-0.5 shrink-0">
        <div className="font-mono text-[11px] text-gray-400">cluster status</div>
        <div className="font-medium text-gray-700">
          {profiles.length} {profiles.length === 1 ? "profile" : "profiles"} · {onlineWorkers}{" "}
          {onlineWorkers === 1 ? "worker" : "workers"}
        </div>
        <div className="font-mono text-[11px] text-gray-400">
          {snapshots.length} snapshots · {envs.length} cached envs
        </div>
      </div>
    </div>
  );

  return (
    <div className="min-h-screen bg-white text-gray-900 flex">
      {/* Desktop sidebar */}
      <aside className="hidden lg:block w-60 shrink-0 border-r border-gray-200 bg-white sticky top-0 h-screen">
        {sidebarContent}
      </aside>

      {/* Mobile slide-over navigation drawer */}
      {mobileNavOpen && (
        <div
          className="fixed inset-0 z-40 bg-black/25 lg:hidden flex"
          onClick={(e) => {
            if (e.target === e.currentTarget) setMobileNavOpen(false);
          }}
        >
          <aside className="w-64 max-w-[82vw] h-full border-r border-gray-200 bg-white shadow-xl">
            {sidebarContent}
          </aside>
        </div>
      )}

      {/* Main */}
      <main className="flex-1 min-w-0 flex flex-col bg-white">
        <header className="sticky top-0 z-30 h-14 px-4 sm:px-6 lg:px-8 border-b border-gray-200 bg-white/95 backdrop-blur flex items-center justify-between gap-3">
          <div className="flex items-center gap-2.5 min-w-0">
            <button
              type="button"
              onClick={() => setMobileNavOpen(true)}
              aria-label="Open navigation menu"
              className="lg:hidden p-1.5 -ml-1 rounded-md text-gray-600 hover:bg-gray-100 hover:text-gray-900"
            >
              <Menu className="w-5 h-5" />
            </button>
            <div className="lg:hidden w-5 h-5 rounded bg-blue-600 text-white flex items-center justify-center font-mono text-[11px] font-bold shrink-0">
              b
            </div>
            <h1 className="text-sm sm:text-base font-semibold text-gray-900 truncate">
              {activeTitle}
            </h1>
          </div>
          <div className="flex items-center gap-2 shrink-0">
            <button
              type="button"
              onClick={loadAll}
              className="inline-flex items-center gap-1.5 px-2.5 sm:px-3 py-1.5 text-xs font-medium border border-gray-200 rounded-md hover:bg-gray-50 text-gray-700"
            >
              <RefreshCw className="w-3.5 h-3.5" />
              <span className="hidden sm:inline">Refresh</span>
            </button>
          </div>
        </header>

        <div className="p-4 sm:p-6 lg:p-8 max-w-6xl w-full space-y-6">
          {nav === "overview" && (
            <OverviewView
              stats={stats}
              builds={builds}
              workers={workers}
              profiles={profiles}
              snapshotCount={snapshots.length}
              onSelectBuild={setSelectedBuild}
              onNewBuild={() => handleSelectNav("submit")}
            />
          )}
          {nav === "packages" && (
            <PackagesView
              packages={packages}
              tags={tags}
              profiles={profiles}
              workers={workers}
              builds={builds}
              impactSeed={impactSeed}
              onSelectBuild={setSelectedBuild}
              onRefresh={loadAll}
              onNotify={flash}
              onBuildPackage={() => handleSelectNav("submit")}
            />
          )}
          {nav === "builds" && (
            <BuildsView
              builds={builds}
              profiles={profiles}
              tags={tags}
              onSelect={setSelectedBuild}
              onRefresh={loadAll}
              onNotify={flash}
            />
          )}
          {nav === "submit" && (
            <SubmitView
              targets={targets}
              packages={packages}
              onSubmitted={async (b) => {
                await loadAll();
                setSelectedBuild(b);
                setNav("builds");
                flash(`Submitted ${b.nvr}`);
              }}
              onNotify={flash}
            />
          )}
          {nav === "orchestration" && (
            <OrchestrationView
              tags={tags}
              targets={targets}
              sideTags={sideTags}
              chains={chains}
              massRebuilds={massRebuilds}
              mirrors={mirrors}
              onRefresh={loadAll}
              onNotify={flash}
            />
          )}
          {nav === "distros" && (
            <DistrosView
              profiles={profiles}
              tags={tags}
              targets={targets}
              onRefresh={loadAll}
              onNotify={flash}
            />
          )}
          {nav === "env" && (
            <EnvCacheView
              envs={envs}
              snapshots={snapshots}
              profiles={profiles}
              tags={tags}
              onRefresh={loadAll}
              onNotify={flash}
              onLookupImpact={handleLookupImpact}
            />
          )}
          {nav === "repos" && (
            <ReposKeysView profiles={profiles} tags={tags} keys={keys} onNotify={flash} />
          )}
          {nav === "workers" && (
            <WorkersHooksView
              workers={workers}
              webhooks={webhooks}
              targets={targets}
              audit={audit}
              onRefresh={loadAll}
              onNotify={flash}
            />
          )}
        </div>
      </main>

      {/* Non-blocking toast notification */}
      {notice && (
        <div className="fixed bottom-4 right-4 left-4 sm:left-auto z-50 sm:max-w-md flex items-center justify-between gap-3 px-3.5 py-2.5 rounded-lg bg-white border border-blue-200 shadow-lg text-xs text-blue-700">
          <span className="break-words">{notice}</span>
          <button
            type="button"
            onClick={() => setNotice(null)}
            aria-label="Dismiss notification"
            className="text-blue-400 hover:text-blue-700 shrink-0"
          >
            <X className="w-3.5 h-3.5" />
          </button>
        </div>
      )}

      {selectedBuild && (
        <BuildDetailDrawer
          build={selectedBuild}
          tags={tags}
          onClose={() => setSelectedBuild(null)}
          onRefresh={loadAll}
          onNotify={flash}
          onLookupImpact={handleLookupImpact}
        />
      )}
    </div>
  );
}
