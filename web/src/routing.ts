export type NavKey =
  | "overview"
  | "tasks"
  | "packages"
  | "builds"
  | "submit"
  | "orchestration"
  | "distros"
  | "env"
  | "repos"
  | "workers";

export type PackagesTab = "list" | "impact";
export type DistrosTab = "targets" | "tags" | "profiles";

export interface AppRoute {
  nav: NavKey;
  packagesTab: PackagesTab;
  selectedPackage: string | null;
  impactQuery: {
    pkg: string;
    version: string;
    release: string;
    arch: string;
    distro: string;
  } | null;
  distrosTab: DistrosTab;
  selectedTag: string | null;
  selectedTarget: string | null;
  selectedTask: string | null;
  selectedBuild: string | null;
  submitTarget: string | null;
  submitPackage: string | null;
}

export const DEFAULT_ROUTE: AppRoute = {
  nav: "overview",
  packagesTab: "list",
  selectedPackage: null,
  impactQuery: null,
  distrosTab: "targets",
  selectedTag: null,
  selectedTarget: null,
  selectedTask: null,
  selectedBuild: null,
  submitTarget: null,
  submitPackage: null,
};

const SIMPLE_NAV: Record<string, NavKey> = {
  overview: "overview",
  builds: "builds",
  orchestration: "orchestration",
  env: "env",
  repos: "repos",
  workers: "workers",
};

export function parseHashRoute(rawHash: string): AppRoute {
  const cleaned = rawHash.replace(/^#\/?/, "");
  if (!cleaned) return { ...DEFAULT_ROUTE };

  const [rawPath, rawSearch = ""] = cleaned.split("?");
  const parts = rawPath
    .split("/")
    .filter(Boolean)
    .map((p) => {
      try {
        return decodeURIComponent(p);
      } catch {
        return p;
      }
    });
  const params = new URLSearchParams(rawSearch);

  const head = parts[0] ?? "overview";

  if (head === "packages") {
    if (parts[1] === "impact") {
      const pkg = params.get("pkg") ?? "";
      return {
        ...DEFAULT_ROUTE,
        nav: "packages",
        packagesTab: "impact",
        impactQuery: pkg
          ? {
              pkg,
              version: params.get("version") ?? "",
              release: params.get("release") ?? "",
              arch: params.get("arch") ?? "",
              distro: params.get("distro") ?? "",
            }
          : null,
      };
    }
    if (parts[1]) {
      return {
        ...DEFAULT_ROUTE,
        nav: "packages",
        packagesTab: "list",
        selectedPackage: parts.slice(1).join("/"),
      };
    }
    return { ...DEFAULT_ROUTE, nav: "packages", packagesTab: "list" };
  }

  if (head === "tags") {
    return {
      ...DEFAULT_ROUTE,
      nav: "distros",
      distrosTab: "tags",
      selectedTag: parts[1] ? parts.slice(1).join("/") : null,
    };
  }

  if (head === "targets") {
    return {
      ...DEFAULT_ROUTE,
      nav: "distros",
      distrosTab: "targets",
      selectedTarget: parts[1] ? parts.slice(1).join("/") : null,
    };
  }

  if (head === "distros" || head === "profiles") {
    return {
      ...DEFAULT_ROUTE,
      nav: "distros",
      distrosTab: "profiles",
    };
  }

  if (head === "tasks") {
    return {
      ...DEFAULT_ROUTE,
      nav: "tasks",
      selectedTask: parts[1] ? parts.slice(1).join("/") : null,
    };
  }

  if (head === "builds") {
    return {
      ...DEFAULT_ROUTE,
      nav: "builds",
      selectedBuild: parts[1] ? parts.slice(1).join("/") : null,
    };
  }

  if (head === "submit") {
    return {
      ...DEFAULT_ROUTE,
      nav: "submit",
      submitTarget: params.get("target") || null,
      submitPackage: params.get("pkg") || null,
    };
  }

  if (SIMPLE_NAV[head]) {
    return { ...DEFAULT_ROUTE, nav: SIMPLE_NAV[head] };
  }

  return { ...DEFAULT_ROUTE };
}

export function buildHashRoute(route: Partial<AppRoute> & { nav: NavKey }): string {
  switch (route.nav) {
    case "packages": {
      if (route.selectedPackage) {
        return `#/packages/${encodeURIComponent(route.selectedPackage)}`;
      }
      if (route.packagesTab === "impact") {
        const sp = new URLSearchParams();
        if (route.impactQuery?.pkg) sp.set("pkg", route.impactQuery.pkg);
        if (route.impactQuery?.version) sp.set("version", route.impactQuery.version);
        if (route.impactQuery?.release) sp.set("release", route.impactQuery.release);
        if (route.impactQuery?.arch) sp.set("arch", route.impactQuery.arch);
        if (route.impactQuery?.distro) sp.set("distro", route.impactQuery.distro);
        const qs = sp.toString();
        return qs ? `#/packages/impact?${qs}` : "#/packages/impact";
      }
      return "#/packages";
    }
    case "distros": {
      if (route.selectedTag) {
        return `#/tags/${encodeURIComponent(route.selectedTag)}`;
      }
      if (route.selectedTarget) {
        return `#/targets/${encodeURIComponent(route.selectedTarget)}`;
      }
      if (route.distrosTab === "tags") return "#/tags";
      if (route.distrosTab === "profiles") return "#/profiles";
      return "#/targets";
    }
    case "tasks": {
      return route.selectedTask
        ? `#/tasks/${encodeURIComponent(route.selectedTask)}`
        : "#/tasks";
    }
    case "builds": {
      return route.selectedBuild
        ? `#/builds/${encodeURIComponent(route.selectedBuild)}`
        : "#/builds";
    }
    case "submit": {
      const sp = new URLSearchParams();
      if (route.submitTarget) sp.set("target", route.submitTarget);
      if (route.submitPackage) sp.set("pkg", route.submitPackage);
      const qs = sp.toString();
      return qs ? `#/submit?${qs}` : "#/submit";
    }
    default:
      return `#/${route.nav}`;
  }
}

export function pushHash(hash: string, replace = false): void {
  if (typeof window === "undefined") return;
  if (window.location.hash === hash) return;
  if (replace) {
    window.history.replaceState(null, "", hash);
  } else {
    window.location.hash = hash;
  }
}
