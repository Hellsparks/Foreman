/** Models section (doc 24): browse MakerWorld and Printables through the server, import
 *  into the Library. Every site request and image goes through Foreman; tokens stay there. */
import { request } from "./client";
import type { FeedRow } from "./types/FeedRow";
import type { MakerworldUsage } from "./types/MakerworldUsage";
import type { ModelCard } from "./types/ModelCard";
import type { ModelCategory } from "./types/ModelCategory";
import type { ModelDetail } from "./types/ModelDetail";
import type { ModelImportOutcome } from "./types/ModelImportOutcome";
import type { ModelImportRequest } from "./types/ModelImportRequest";
import type { ModelLicence } from "./types/ModelLicence";
import type { ModelPage } from "./types/ModelPage";
import type { ModelReview } from "./types/ModelReview";
import type { ModelSiteHealth } from "./types/ModelSiteHealth";
import type { ModelsWebSettings } from "./types/ModelsWebSettings";
import type { ModelVariant } from "./types/ModelVariant";
import type { MakerworldDefaultAccount } from "./types/MakerworldDefaultAccount";
import type { ParsedModelUrl } from "./types/ParsedModelUrl";
import type { ProfileVariant } from "./types/ProfileVariant";
import type { FileVariant } from "./types/FileVariant";
import type { ReviewPage } from "./types/ReviewPage";
import type { Site } from "./types/Site";
import type { SiteInfo } from "./types/SiteInfo";

export type {
  FeedRow,
  FileVariant,
  MakerworldDefaultAccount,
  MakerworldUsage,
  ModelCard,
  ModelCategory,
  ModelDetail,
  ModelImportOutcome,
  ModelLicence,
  ModelPage,
  ModelReview,
  ModelSiteHealth,
  ModelsWebSettings,
  ModelVariant,
  ParsedModelUrl,
  ProfileVariant,
  ReviewPage,
  Site,
  SiteInfo,
};

const base = "/api/models-web";
const enc = encodeURIComponent;

export interface SearchParams {
  query: string;
  sort?: string | null;
  category?: string | null;
  /** Site licence codes (MakerWorld only; Printables filters on the cards). */
  licences?: string[];
  cursor?: string | null;
}

function qs(p: Record<string, string | null | undefined>): string {
  const u = new URLSearchParams();
  for (const [k, v] of Object.entries(p)) if (v != null && v !== "") u.set(k, v);
  const s = u.toString();
  return s ? `?${s}` : "";
}

export const modelsApi = {
  sites: () => request<SiteInfo[]>("GET", `${base}/sites`),
  health: () => request<ModelSiteHealth[]>("GET", `${base}/health`),
  home: (site: Site) => request<FeedRow[]>("GET", `${base}/home/${site}`),
  feed: (site: Site, key: string, cursor?: string | null) =>
    request<ModelPage>("GET", `${base}/feed/${site}/${enc(key)}${qs({ cursor })}`),
  categories: (site: Site) => request<ModelCategory[]>("GET", `${base}/categories/${site}`),
  search: (site: Site, p: SearchParams) =>
    request<ModelPage>(
      "GET",
      `${base}/search/${site}${qs({
        query: p.query,
        sort: p.sort,
        category: p.category,
        licences: p.licences?.length ? p.licences.join(",") : null,
        cursor: p.cursor,
      })}`,
    ),
  model: (site: Site, id: string) => request<ModelDetail>("GET", `${base}/model/${site}/${enc(id)}`),
  reviews: (site: Site, id: string, cursor?: string | null) =>
    request<ReviewPage>("GET", `${base}/reviews/${site}/${enc(id)}${qs({ cursor })}`),
  resolveUrl: (url: string) => request<ParsedModelUrl>("POST", `${base}/resolve-url`, { url }),
  import: (body: ModelImportRequest) => request<ModelImportOutcome>("POST", `${base}/import`, body),
  usage: () => request<MakerworldUsage[]>("GET", `${base}/makerworld/usage`),
  settings: () => request<ModelsWebSettings>("GET", "/api/settings/models-web"),
  setDefault: (accountId: number | null) =>
    request<ModelsWebSettings>("PUT", "/api/settings/models-web", { makerworld_default: accountId }),
};
