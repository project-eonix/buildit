export type BuildState =
  | "queued"
  | "preparing"
  | "env_building"
  | "building"
  | "signing"
  | "indexing"
  | "succeeded"
  | "failed"
  | "canceled";

export interface PackageSummary {
  id: string;
  name: string;
  description: string;
  upstream_repo_url: string;
  default_ref: string;
  owner: string;
  created_at: string;
  allowed_tags: string[];
  build_count: number;
  succeeded_count: number;
  distros: string[];
}

export interface OverviewStats {
  total_builds: number;
  succeeded_builds: number;
  active_builds: number;
  cache_hit_rate: number;
  env_image_count: number;
  env_storage_bytes: number;
  online_workers: number;
  distro_count: number;
  package_count?: number;
}

export interface BuildManifest {
  schema_version: number;
  distro_profile_id: string;
  arch: string;
  buildroot_mode: "repo-scratch" | "base-image";
  base_env_key: string;
  env_key: string;
  env_image_ref: string;
  env_image_digest: string | null;
  env_cache_hit: boolean;
  base_cache_hit: boolean;
  repo_snapshot_id: string;
  source_uri: string;
  source_ref: string;
  source_commit: string | null;
  source_sha256: string | null;
  resolved_build_deps: string[];
  network_isolated: boolean;
  built_at: string;
}

export interface BuildArtifactDto {
  filename: string;
  arch: string;
  size_bytes: number;
  sha256: string;
  signed: boolean;
  download_url: string;
}

export interface BuildRecord {
  id: string;
  package_id?: string | null;
  target_name: string;
  distro_profile_id: string;
  package_name: string;
  nvr: string;
  is_scratch: boolean;
  source_type: "git" | "upload" | "webhook" | "rebuild";
  source_uri: string;
  source_ref: string;
  source_commit: string | null;
  arches: string[];
  tags: string[];
  state: BuildState;
  env_key: string | null;
  env_cache_hit: boolean | null;
  base_cache_hit: boolean | null;
  error_summary: string | null;
  manifest: BuildManifest | null;
  artifacts: BuildArtifactDto[];
  repo_index_sha256: string | null;
  base_dockerfile: string | null;
  buildroot_dockerfile: string | null;
  created_by: string;
  created_at: string;
  finished_at: string | null;
}

export interface LogEntry {
  id: number;
  stage: string;
  stream: string;
  line: string;
  timestamp: string;
}

export interface DistroProfileDto {
  id: string;
  raw_yaml: string;
  version: string;
  family: "rpm" | "apk" | "custom";
  display_name: string;
  arches: string[];
  buildroot: {
    mode: "repo-scratch" | "base-image";
    bootstrap_image: string | null;
    base_packages: string[];
  };
  repositories: { name: string; url_template: string; enabled: boolean }[];
}

export interface TagRecord {
  id: string;
  name: string;
  distro_profile_id: string;
  parent_tags: string[];
  locked: boolean;
  description: string;
}

export interface TargetRecord {
  id: string;
  name: string;
  distro_profile_id: string;
  build_tag: string;
  dest_tag: string;
  enabled_arches: string[];
}

export interface EnvImageRecord {
  env_key: string;
  layer_kind: "buildroot" | "base";
  parent_env_key: string | null;
  distro_profile_id: string;
  arch: string;
  buildroot_mode: "repo-scratch" | "base-image";
  repo_snapshot_id: string | null;
  oci_ref: string;
  deps: string[];
  size_bytes: number;
  hit_count: number;
  pinned: boolean;
  last_used_at: string;
}

export interface WorkerRecord {
  id: string;
  name: string;
  arch: string;
  runtime_kind: string;
  concurrency: number;
  active_tasks: number;
  status: string;
  last_heartbeat_at: string;
}

export interface PublicKeyMeta {
  id: string;
  name: string;
  algo: string;
  fingerprint: string;
  public_key_pem: string;
  key_ref: string;
}

export interface WebhookRecord {
  id: string;
  name: string;
  provider: string;
  repo_url: string;
  branch_pattern: string;
  target_name: string;
  scratch_on_pr: boolean;
  enabled: boolean;
}

export interface AuditLogEntry {
  id: number;
  actor: string;
  action: string;
  resource_type: string;
  resource_id: string;
  created_at: string;
}
