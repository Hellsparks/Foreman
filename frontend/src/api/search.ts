/** Command palette search (docs/02, docs/03): `GET /api/search`. */
import { request } from "./client";
import type { SearchHit } from "./types/SearchHit";
import type { SearchKind } from "./types/SearchKind";
import type { SearchResults } from "./types/SearchResults";

export type { SearchHit, SearchKind, SearchResults };

export const search = {
  /** Hits grouped by kind; `limit` caps each kind (server default 5). */
  query: (q: string, limit?: number) =>
    request<SearchResults>(
      "GET",
      `/api/search?q=${encodeURIComponent(q)}${limit != null ? `&limit=${limit}` : ""}`,
    ),
};
