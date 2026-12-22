import { useCallback, useEffect, useRef, useState } from "react";
import {
  Activity,
  Box,
  GitBranch,
  Keyboard,
  KeyRound,
  Layers,
  ListTodo,
  LogIn,
  LogOut,
  Menu,
  Package,
  Plus,
  RefreshCw,
  Server,
  Shield,
  User,
  X,
} from "lucide-react";
import { api, setUnauthorizedHandler } from "./api";
import { ApiTokensModal } from "./components/ApiTokensModal";
import { AuthLoginModal } from "./components/AuthLoginModal";
import { BuildDetailDrawer } from "./components/BuildDetailDrawer";
import { ShortcutHelpModal } from "./components/ShortcutHelpModal";
import { TaskDetailDrawer } from "./components/TaskDetailDrawer";
import { isTypingTarget } from "./hooks/useKeyboardShortcuts";
import {
  type AppRoute,
  buildHashRoute,
  type DistrosTab,
  type NavKey,
  type PackagesTab,
  parseHashRoute,
  pushHash,
} from "./routing";
import { BuildsView } from "./views/BuildsView";
import { DistrosView } from "./views/DistrosView";
import { EnvCacheView } from "./views/EnvCacheView";
import { OrchestrationView } from "./views/OrchestrationView";
import { OverviewView } from "./views/OverviewView";
import { type ImpactLookupSeed, PackagesView } from "./views/PackagesView";
import { ReposKeysView } from "./views/ReposKeysView";
import { SubmitView } from "./views/SubmitView";
import { TasksView } from "./views/TasksView";
import { WorkersHooksView } from "./views/WorkersHooksView";
import type {
  AuditLogEntry,
  AuthStatus,
  BuildRecord,
  ChainBuildRecord,
  DistroProfileDto,
  EnvImageRecord,
  MassRebuildRecord,
  MirrorRecord,
  OverviewStats,
  PackageSummary,
  Principal,
  PublicKeyMeta,
  RepoSnapshotRecord,
  SideTagSummary,
  SubmitPrefill,
  TagRecord,
  TargetRecord,
  TaskCounts,
  TaskRecord,
  WebhookRecord,
  WorkerRecord,
} from "./types";

const NAV_ITEMS: { key: NavKey; label: string; icon: typeof Activity }[] = [
  { key: "overview", label: "Overview", icon: Activity },
  { key: "tasks", label: "Tasks", icon: ListTodo },
  { key: "packages", label: "Packages", icon: Box },
  { key: "builds", label: "Builds", icon: Package },
  { key: "submit", label: "Submit Build", icon: Plus },
  { key: "orchestration", label: "Chains & Mirrors", icon: GitBranch },
  { key: "distros", label: "Targets & Tags", icon: Layers },
  { key: "env", label: "Env Cache & Snapshots", icon: RefreshCw },
  { key: "repos", label: "Repos & Keys", icon: KeyRound },
  { key: "workers", label: "Workers & Hooks", icon: Server },
];

export function App() {
  const initialRoute = useRef<AppRoute>(
    typeof window !== "undefined" ? parseHashRoute(window.location.hash) : parseHashRoute("")
  );

  const [nav, setNav] = useState<NavKey>(initialRoute.current.nav);
  const [packagesTab, setPackagesTab] = useState<PackagesTab>(initialRoute.current.packagesTab);
  const [selectedPackage, setSelectedPackage] = useState<string | null>(
    initialRoute.current.selectedPackage
  );
  const [distrosTab, setDistrosTab] = useState<DistrosTab>(initialRoute.current.distrosTab);
  const [selectedTag, setSelectedTag] = useState<string | null>(initialRoute.current.selectedTag);
  const [selectedTarget, setSelectedTarget] = useState<string | null>(
    initialRoute.current.selectedTarget
  );
  const [selectedTaskId, setSelectedTaskId] = useState<string | null>(
    initialRoute.current.selectedTask
  );
  const [pendingBuildId, setPendingBuildId] = useState<string | null>(
    initialRoute.current.selectedBuild
  );
  const [submitPrefill, setSubmitPrefill] = useState<SubmitPrefill | null>(() => {
    const r = initialRoute.current;
    if (r.nav === "submit" && (r.submitTarget || r.submitPackage)) {
      return {
        targetName: r.submitTarget ?? undefined,
        packageName: r.submitPackage ?? undefined,
        nonce: Date.now(),
      };
    }
    return null;
  });
  const [impactSeed, setImpactSeed] = useState<ImpactLookupSeed | null>(() => {
    const q = initialRoute.current.impactQuery;
    if (q?.pkg) {
      return {
        pkgName: q.pkg,
        version: q.version || undefined,
        release: q.release || undefined,
        arch: q.arch || undefined,
        distro: q.distro || undefined,
        nonce: Date.now(),
      };
    }
    return null;
  });

  const [mobileNavOpen, setMobileNavOpen] = useState(false);
  const [shortcutHelpOpen, setShortcutHelpOpen] = useState(false);
  const [loginModalOpen, setLoginModalOpen] = useState(false);
  const [tokensModalOpen, setTokensModalOpen] = useState(false);
  const [authStatus, setAuthStatus] = useState<AuthStatus | null>(null);
  const gChordTimerRef = useRef<number | null>(null);

  const [stats, setStats] = useState<OverviewStats | null>(null);
  const [packages, setPackages] = useState<PackageSummary[]>([]);
  const [builds, setBuilds] = useState<BuildRecord[]>([]);
  const [tasks, setTasks] = useState<TaskRecord[]>([]);
  const [taskCounts, setTaskCounts] = useState<TaskCounts | null>(null);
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
  const [notice, setNotice] = useState<string | null>(null);

  const applyRoute = useCallback((r: AppRoute) => {
    setNav(r.nav);
    setPackagesTab(r.packagesTab);
    setSelectedPackage(r.selectedPackage);
    setDistrosTab(r.distrosTab);
    setSelectedTag(r.selectedTag);
    setSelectedTarget(r.selectedTarget);
    setSelectedTaskId(r.selectedTask);
    if (r.nav === "builds" && r.selectedBuild) {
      setPendingBuildId(r.selectedBuild);
    } else if (r.nav === "builds") {
      setPendingBuildId(null);
      setSelectedBuild(null);
    }
    if (r.nav === "packages" && r.packagesTab === "impact" && r.impactQuery?.pkg) {
      setImpactSeed({
        pkgName: r.impactQuery.pkg,
        version: r.impactQuery.version || undefined,
        release: r.impactQuery.release || undefined,
        arch: r.impactQuery.arch || undefined,
        distro: r.impactQuery.distro || undefined,
        nonce: Date.now(),
      });
    }
    if (r.nav === "submit" && (r.submitTarget || r.submitPackage)) {
      setSubmitPrefill({
        targetName: r.submitTarget ?? undefined,
        packageName: r.submitPackage ?? undefined,
        nonce: Date.now(),
      });
    }
    setMobileNavOpen(false);
  }, []);

  // Listen to browser Back/Forward hash navigation
  useEffect(() => {
    const onHashChange = () => {
      applyRoute(parseHashRoute(window.location.hash));
    };
    window.addEventListener("hashchange", onHashChange);
    return () => window.removeEventListener("hashchange", onHashChange);
  }, [applyRoute]);

  const loadAll = useCallback(async () => {
    try {
      const status = await api.authStatus().catch(
        (): AuthStatus => ({
          auth_required: false,
          methods: ["token"],
          principal: null,
          session_ttl_secs: 604800,
        })
      );
      setAuthStatus(status);
      const canFetchWebhooks = !status.auth_required || status.principal !== null;

      const [ov, pkgs, bs, tasksRes, ps, ts, tgs, es, snapsRes, ws, ks, whs, au, sts, chs, mrs, mirs] =
        await Promise.all([
          api.overview(),
          api.packages(),
          api.builds(),
          api.tasks({ limit: 200 }).catch(() => ({ tasks: [], total: 0, counts: null })),
          api.profiles(),
          api.tags(),
          api.targets(),
          api.envImages(),
          api.repoSnapshots().catch(() => ({ snapshots: [] })),
          api.workers(),
          api.keys(),
          canFetchWebhooks ? api.webhooks().catch(() => []) : Promise.resolve([]),
          api.audit(),
          api.sideTags(),
          api.chains(),
          api.massRebuilds(),
          api.mirrors(),
        ]);
      setStats(ov);
      setPackages(pkgs);
      setBuilds(bs);
      setTasks(tasksRes.tasks ?? []);
      setTaskCounts(tasksRes.counts ?? null);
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
    setUnauthorizedHandler(() => {
      setLoginModalOpen(true);
      api
        .authStatus()
        .then(setAuthStatus)
        .catch(() => {});
    });
    return () => setUnauthorizedHandler(null);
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

  const handleSelectNav = useCallback(
    (key: NavKey) => {
      setNav(key);
      if (key === "packages") {
        setSelectedPackage(null);
        setPackagesTab("list");
        pushHash(buildHashRoute({ nav: "packages", packagesTab: "list" }));
      } else if (key === "distros") {
        setSelectedTag(null);
        setSelectedTarget(null);
        pushHash(buildHashRoute({ nav: "distros", distrosTab }));
      } else if (key === "tasks") {
        setSelectedTaskId(null);
        pushHash(buildHashRoute({ nav: "tasks", selectedTask: null }));
      } else {
        pushHash(buildHashRoute({ nav: key }));
      }
      setMobileNavOpen(false);
    },
    [distrosTab]
  );

  const navigateToPackage = useCallback((name: string | null) => {
    setNav("packages");
    setPackagesTab("list");
    setSelectedPackage(name);
    pushHash(buildHashRoute({ nav: "packages", packagesTab: "list", selectedPackage: name }));
    setMobileNavOpen(false);
  }, []);

  const navigateToPackagesTab = useCallback((tab: PackagesTab) => {
    setNav("packages");
    setSelectedPackage(null);
    setPackagesTab(tab);
    pushHash(buildHashRoute({ nav: "packages", packagesTab: tab }));
  }, []);

  const navigateToTag = useCallback((name: string | null) => {
    setNav("distros");
    setDistrosTab("tags");
    setSelectedTarget(null);
    setSelectedTag(name);
    pushHash(buildHashRoute({ nav: "distros", distrosTab: "tags", selectedTag: name }));
    setMobileNavOpen(false);
  }, []);

  const navigateToTarget = useCallback((name: string | null) => {
    setNav("distros");
    setDistrosTab("targets");
    setSelectedTag(null);
    setSelectedTarget(name);
    pushHash(buildHashRoute({ nav: "distros", distrosTab: "targets", selectedTarget: name }));
    setMobileNavOpen(false);
  }, []);

  const navigateToDistrosTab = useCallback((tab: DistrosTab) => {
    setNav("distros");
    setSelectedTag(null);
    setSelectedTarget(null);
    setDistrosTab(tab);
    pushHash(buildHashRoute({ nav: "distros", distrosTab: tab }));
  }, []);

  const handleLookupImpact = useCallback((pkgName: string, version?: string) => {
    setImpactSeed({ pkgName, version, nonce: Date.now() });
    setNav("packages");
    setSelectedPackage(null);
    setPackagesTab("impact");
    pushHash(
      buildHashRoute({
        nav: "packages",
        packagesTab: "impact",
        impactQuery: {
          pkg: pkgName,
          version: version ?? "",
          release: "",
          arch: "",
          distro: "",
        },
      })
    );
    setMobileNavOpen(false);
  }, []);

  const handleUpdateImpactQuery = useCallback(
    (q: { pkg: string; version: string; release: string; arch: string; distro: string } | null) => {
      pushHash(
        buildHashRoute({
          nav: "packages",
          packagesTab: "impact",
          impactQuery: q,
        }),
        true
      );
    },
    []
  );

  const navigateToSubmit = useCallback((opts?: { packageName?: string; targetName?: string }) => {
    setSubmitPrefill({
      packageName: opts?.packageName,
      targetName: opts?.targetName,
      nonce: Date.now(),
    });
    setNav("submit");
    pushHash(
      buildHashRoute({
        nav: "submit",
        submitPackage: opts?.packageName ?? null,
        submitTarget: opts?.targetName ?? null,
      })
    );
    setMobileNavOpen(false);
  }, []);

  // Global desktop keyboard shortcuts (`?`, `r`, and `g` navigation chords)
  useEffect(() => {
    const clearChord = () => {
      if (gChordTimerRef.current !== null) {
        window.clearTimeout(gChordTimerRef.current);
        gChordTimerRef.current = null;
      }
    };

    const onKeyDown = (e: KeyboardEvent) => {
      if (e.metaKey || e.ctrlKey || e.altKey) return;
      if (isTypingTarget(e.target)) return;
      if (document.querySelector('[role="dialog"]')) return;

      const key = e.key.toLowerCase();

      if (gChordTimerRef.current !== null) {
        clearChord();
        if (key === "o") {
          e.preventDefault();
          handleSelectNav("overview");
        } else if (key === "k") {
          e.preventDefault();
          handleSelectNav("tasks");
        } else if (key === "p") {
          e.preventDefault();
          navigateToPackagesTab("list");
        } else if (key === "i") {
          e.preventDefault();
          navigateToPackagesTab("impact");
        } else if (key === "b") {
          e.preventDefault();
          handleSelectNav("builds");
        } else if (key === "s") {
          e.preventDefault();
          handleSelectNav("submit");
        } else if (key === "t") {
          e.preventDefault();
          navigateToDistrosTab("targets");
        } else if (key === "d") {
          e.preventDefault();
          navigateToDistrosTab("profiles");
        }
        return;
      }

      if (e.key === "?") {
        e.preventDefault();
        setShortcutHelpOpen(true);
      } else if (key === "r") {
        e.preventDefault();
        loadAll();
        flash("Refreshed");
      } else if (key === "g") {
        gChordTimerRef.current = window.setTimeout(() => {
          gChordTimerRef.current = null;
        }, 900);
      }
    };

    window.addEventListener("keydown", onKeyDown);
    return () => {
      clearChord();
      window.removeEventListener("keydown", onKeyDown);
    };
  }, [handleSelectNav, navigateToPackagesTab, navigateToDistrosTab, loadAll, flash]);

  const activeTitle = (() => {
    if (nav === "packages") {
      if (selectedPackage) return "Package Detail";
      if (packagesTab === "impact") return "Impact Lookup";
      return "Packages";
    }
    if (nav === "distros") {
      if (selectedTag) return "Tag Detail";
      if (selectedTarget) return "Target Detail";
      if (distrosTab === "tags") return "Tags";
      if (distrosTab === "profiles") return "Distro Profiles";
      return "Targets";
    }
    return NAV_ITEMS.find((i) => i.key === nav)?.label ?? "buildit";
  })();

  const onlineWorkers = workers.filter((w) => w.status === "online").length;
  const activeTaskCount = taskCounts?.active ?? stats?.active_tasks ?? 0;

  const principal = authStatus?.principal ?? null;
  const authRequired = authStatus?.auth_required ?? false;
  const isSignedIn = Boolean(principal && principal.provider !== "anonymous");
  const isAdmin = Boolean(principal?.roles.includes("admin"));
  const webhooksLocked = authRequired && !principal;
  const canManageWebhooks =
    !authRequired ||
    Boolean(principal && (principal.roles.includes("admin") || principal.roles.includes("maintainer")));
  const primaryRole = principal?.roles.includes("admin")
    ? "admin"
    : principal?.roles.includes("maintainer")
      ? "maintainer"
      : principal?.roles.includes("builder")
        ? "builder"
        : principal?.roles[0] ?? "viewer";

  const handleLoginSuccess = useCallback(
    async (p: Principal) => {
      await loadAll();
      flash(`Signed in as ${p.display_name}`);
    },
    [loadAll, flash]
  );

  const handleLogout = useCallback(async () => {
    try {
      await api.authLogout();
      setTokensModalOpen(false);
      await loadAll();
      flash("Signed out");
    } catch (e) {
      flash((e as Error).message);
    }
  }, [loadAll, flash]);

  const openTaskById = useCallback((id: string) => {
    setSelectedTaskId(id);
    if (nav === "tasks") {
      pushHash(buildHashRoute({ nav: "tasks", selectedTask: id }));
    }
  }, [nav]);

  const closeTaskDrawer = useCallback(() => {
    setSelectedTaskId(null);
    if (nav === "tasks") {
      pushHash(buildHashRoute({ nav: "tasks", selectedTask: null }));
    }
  }, [nav]);

  const openBuildById = useCallback(
    async (buildId: string) => {
      const local = builds.find((b) => b.id === buildId);
      if (local) {
        setSelectedBuild(local);
        if (nav === "builds") {
          pushHash(buildHashRoute({ nav: "builds", selectedBuild: buildId }));
        }
        return;
      }
      try {
        const fetched = await api.build(buildId);
        setSelectedBuild(fetched);
        if (nav === "builds") {
          pushHash(buildHashRoute({ nav: "builds", selectedBuild: buildId }));
        }
      } catch (e) {
        flash((e as Error).message);
      }
    },
    [builds, flash, nav]
  );

  useEffect(() => {
    if (!pendingBuildId) return;
    const match = builds.find((b) => b.id === pendingBuildId);
    if (match) {
      setSelectedBuild(match);
      setPendingBuildId(null);
      return;
    }
    let active = true;
    api
      .build(pendingBuildId)
      .then((fetched) => {
        if (active) {
          setSelectedBuild(fetched);
          setPendingBuildId(null);
        }
      })
      .catch(() => {
        // Keep pending until builds list loads or user navigates away
      });
    return () => {
      active = false;
    };
  }, [pendingBuildId, builds]);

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
          className="lg:hidden ml-2 p-1.5 rounded text-gray-400 hover:text-gray-700"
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
              className={`w-full min-h-[40px] flex items-center gap-2.5 px-3 py-2 rounded-md text-sm transition-colors ${
                active
                  ? "bg-blue-50 text-blue-700 font-medium"
                  : "text-gray-600 hover:bg-gray-50 hover:text-gray-900"
              }`}
            >
              <Icon className="w-4 h-4 shrink-0" />
              <span className="truncate">{label}</span>
              {key === "tasks" && activeTaskCount > 0 && (
                <span className="ml-auto px-1.5 py-0.5 rounded-full text-[10px] font-mono bg-blue-100 text-blue-700 font-semibold">
                  {activeTaskCount}
                </span>
              )}
            </button>
          );
        })}
      </nav>
      <div className="p-4 border-t border-gray-200 text-xs text-gray-500 space-y-2.5 shrink-0">
        {authStatus && (
          <div className="pb-2.5 border-b border-gray-100 space-y-1.5">
            {isSignedIn && principal ? (
              <div className="flex items-center justify-between gap-2">
                <div className="min-w-0 flex items-center gap-1.5">
                  {isAdmin ? (
                    <Shield className="w-3.5 h-3.5 text-blue-600 shrink-0" />
                  ) : (
                    <User className="w-3.5 h-3.5 text-gray-500 shrink-0" />
                  )}
                  <span className="font-medium text-gray-800 truncate">
                    {principal.display_name}
                  </span>
                </div>
                <span className="font-mono text-[10px] px-1.5 py-0.5 rounded bg-gray-100 text-gray-600 shrink-0">
                  {primaryRole}
                </span>
              </div>
            ) : (
              <div className="flex items-center justify-between gap-2">
                <span className="text-[11px] text-gray-500">
                  {authRequired ? "Read-only session" : "Auth disabled"}
                </span>
                <button
                  type="button"
                  onClick={() => {
                    setMobileNavOpen(false);
                    setLoginModalOpen(true);
                  }}
                  className="text-[11px] font-medium text-blue-600 hover:text-blue-700"
                >
                  Sign in
                </button>
              </div>
            )}
            {isSignedIn && (
              <div className="flex items-center gap-2">
                {isAdmin && (
                  <button
                    type="button"
                    onClick={() => {
                      setMobileNavOpen(false);
                      setTokensModalOpen(true);
                    }}
                    className="text-[11px] text-gray-600 hover:text-gray-900"
                  >
                    API Tokens
                  </button>
                )}
                {principal?.provider === "session" && (
                  <button
                    type="button"
                    onClick={() => {
                      setMobileNavOpen(false);
                      handleLogout();
                    }}
                    className="text-[11px] text-gray-500 hover:text-rose-600 ml-auto"
                  >
                    Sign out
                  </button>
                )}
              </div>
            )}
          </div>
        )}
        <div className="space-y-0.5">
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
              className="lg:hidden p-2 -ml-1.5 rounded-md text-gray-600 hover:bg-gray-100 hover:text-gray-900"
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
              onClick={() => setShortcutHelpOpen(true)}
              title="Keyboard shortcuts (?)"
              aria-label="Show keyboard shortcuts"
              className="hidden md:inline-flex items-center gap-1.5 px-2.5 py-1.5 text-xs font-medium border border-gray-200 rounded-md hover:bg-gray-50 text-gray-600"
            >
              <Keyboard className="w-3.5 h-3.5" />
              <kbd className="kbd-hint">?</kbd>
            </button>
            <button
              type="button"
              onClick={loadAll}
              className="inline-flex items-center gap-1.5 min-h-[34px] px-2.5 sm:px-3 py-1.5 text-xs font-medium border border-gray-200 rounded-md hover:bg-gray-50 text-gray-700"
            >
              <RefreshCw className="w-3.5 h-3.5" />
              <span className="hidden sm:inline">Refresh</span>
            </button>
            {authStatus && isSignedIn && principal ? (
              <div className="flex items-center gap-1.5">
                {isAdmin && (
                  <button
                    type="button"
                    onClick={() => setTokensModalOpen(true)}
                    title="Manage API tokens"
                    className="hidden sm:inline-flex items-center gap-1.5 min-h-[34px] px-2.5 py-1.5 text-xs font-medium border border-gray-200 rounded-md hover:bg-gray-50 text-gray-700"
                  >
                    <KeyRound className="w-3.5 h-3.5 text-gray-500" />
                    <span>Tokens</span>
                  </button>
                )}
                <div
                  className="hidden sm:inline-flex items-center gap-1.5 min-h-[34px] px-2.5 py-1.5 text-xs border border-gray-200 rounded-md bg-gray-50 text-gray-700"
                  title={`Signed in via ${principal.provider}`}
                >
                  {isAdmin ? (
                    <Shield className="w-3.5 h-3.5 text-blue-600" />
                  ) : (
                    <User className="w-3.5 h-3.5 text-gray-500" />
                  )}
                  <span className="font-medium max-w-[140px] truncate">{principal.display_name}</span>
                  <span className="font-mono text-[10px] px-1.5 py-0.5 rounded bg-white border border-gray-200 text-gray-600">
                    {primaryRole}
                  </span>
                </div>
                {principal.provider === "session" && (
                  <button
                    type="button"
                    onClick={handleLogout}
                    title="Sign out"
                    aria-label="Sign out"
                    className="inline-flex items-center gap-1 min-h-[34px] px-2.5 py-1.5 text-xs font-medium border border-gray-200 rounded-md hover:bg-gray-50 text-gray-600 hover:text-rose-600"
                  >
                    <LogOut className="w-3.5 h-3.5" />
                    <span className="hidden md:inline">Sign out</span>
                  </button>
                )}
              </div>
            ) : authStatus ? (
              <div className="flex items-center gap-1.5">
                {authRequired && (
                  <span className="hidden sm:inline-flex items-center px-2 py-1 text-[11px] font-medium rounded-md bg-gray-100 text-gray-600 border border-gray-200">
                    Read-only
                  </span>
                )}
                <button
                  type="button"
                  onClick={() => setLoginModalOpen(true)}
                  className={`inline-flex items-center gap-1.5 min-h-[34px] px-3 py-1.5 text-xs font-medium rounded-md ${
                    authRequired
                      ? "bg-blue-600 text-white hover:bg-blue-700"
                      : "border border-gray-200 text-gray-700 hover:bg-gray-50"
                  }`}
                >
                  <LogIn className="w-3.5 h-3.5" />
                  <span>Sign in</span>
                </button>
              </div>
            ) : null}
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
              onNewBuild={() => navigateToSubmit()}
            />
          )}
          {nav === "tasks" && (
            <TasksView
              tasks={tasks}
              counts={taskCounts}
              onSelectTask={(t) => openTaskById(t.id)}
              onOpenBuild={openBuildById}
              onRefresh={loadAll}
              onNotify={flash}
            />
          )}
          {nav === "packages" && (
            <PackagesView
              packages={packages}
              tags={tags}
              profiles={profiles}
              workers={workers}
              builds={builds}
              activeTab={packagesTab}
              selectedPackage={selectedPackage}
              impactSeed={impactSeed}
              onChangeTab={navigateToPackagesTab}
              onSelectPackage={navigateToPackage}
              onSelectTag={(t) => navigateToTag(t)}
              onSelectTarget={(tg) => navigateToTarget(tg)}
              onSelectBuild={setSelectedBuild}
              onUpdateImpactQuery={handleUpdateImpactQuery}
              onSubmitForPackage={(pkgName) => navigateToSubmit({ packageName: pkgName })}
              onRefresh={loadAll}
              onNotify={flash}
            />
          )}
          {nav === "builds" && (
            <BuildsView
              builds={builds}
              profiles={profiles}
              tags={tags}
              onSelect={(b) => {
                setSelectedBuild(b);
                pushHash(buildHashRoute({ nav: "builds", selectedBuild: b.id }));
              }}
              onSelectPackage={(p) => navigateToPackage(p)}
              onSelectTarget={(tg) => navigateToTarget(tg)}
              onSelectTag={(t) => navigateToTag(t)}
              onRefresh={loadAll}
              onNotify={flash}
            />
          )}
          {nav === "submit" && (
            <SubmitView
              targets={targets}
              packages={packages}
              prefill={submitPrefill}
              readOnlyAuth={authRequired && !isSignedIn}
              onRequestSignIn={() => setLoginModalOpen(true)}
              onSubmitted={async (b) => {
                await loadAll();
                setSelectedBuild(b);
                handleSelectNav("builds");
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
              packages={packages}
              builds={builds}
              activeTab={distrosTab}
              selectedTag={selectedTag}
              selectedTarget={selectedTarget}
              onChangeTab={navigateToDistrosTab}
              onSelectTag={navigateToTag}
              onSelectTarget={navigateToTarget}
              onSelectPackage={(p) => navigateToPackage(p)}
              onSelectBuild={setSelectedBuild}
              onOpenBuild={openBuildById}
              onSubmitForTarget={(tgName) => navigateToSubmit({ targetName: tgName })}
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
            <ReposKeysView
              profiles={profiles}
              tags={tags}
              keys={keys}
              onSelectTag={(t) => navigateToTag(t)}
              onOpenBuild={openBuildById}
              onNotify={flash}
            />
          )}
          {nav === "workers" && (
            <WorkersHooksView
              workers={workers}
              webhooks={webhooks}
              targets={targets}
              audit={audit}
              webhooksLocked={webhooksLocked}
              canManageWebhooks={canManageWebhooks}
              onRequestSignIn={() => setLoginModalOpen(true)}
              onRefresh={loadAll}
              onNotify={flash}
            />
          )}
        </div>
      </main>

      {/* Non-blocking toast notification */}
      {notice && (
        <div
          role="status"
          aria-live="polite"
          className="fixed bottom-4 right-4 left-4 sm:left-auto z-50 sm:max-w-md flex items-center justify-between gap-3 px-3.5 py-2.5 rounded-lg bg-white border border-blue-200 shadow-lg text-xs text-blue-700"
        >
          <span className="break-words">{notice}</span>
          <button
            type="button"
            onClick={() => setNotice(null)}
            aria-label="Dismiss notification"
            className="text-blue-400 hover:text-blue-700 shrink-0 p-0.5"
          >
            <X className="w-3.5 h-3.5" />
          </button>
        </div>
      )}

      {selectedTaskId && (
        <TaskDetailDrawer
          taskId={selectedTaskId}
          initialTask={tasks.find((t) => t.id === selectedTaskId) ?? null}
          onClose={closeTaskDrawer}
          onSelectTask={openTaskById}
          onOpenBuild={(bid) => {
            openBuildById(bid);
          }}
          onRefresh={loadAll}
          onNotify={flash}
        />
      )}

      {selectedBuild && (
        <BuildDetailDrawer
          build={selectedBuild}
          tags={tags}
          onClose={() => {
            setSelectedBuild(null);
            setPendingBuildId(null);
            if (nav === "builds") {
              pushHash(buildHashRoute({ nav: "builds", selectedBuild: null }));
            }
          }}
          onRefresh={loadAll}
          onNotify={flash}
          onLookupImpact={handleLookupImpact}
          onSelectPackage={(p) => navigateToPackage(p)}
          onSelectTarget={(tg) => navigateToTarget(tg)}
          onSelectTag={(t) => navigateToTag(t)}
        />
      )}

      {shortcutHelpOpen && <ShortcutHelpModal onClose={() => setShortcutHelpOpen(false)} />}

      {loginModalOpen && (
        <AuthLoginModal
          authStatus={authStatus}
          onSuccess={handleLoginSuccess}
          onClose={() => setLoginModalOpen(false)}
        />
      )}

      {tokensModalOpen && isAdmin && (
        <ApiTokensModal onClose={() => setTokensModalOpen(false)} onNotify={flash} />
      )}
    </div>
  );
}
