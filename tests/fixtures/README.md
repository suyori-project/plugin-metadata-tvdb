# TVDB response samples

These JSON files select fields from responses published by users in TheTVDB's [v4 API issue tracker](https://github.com/thetvdb/v4-api/issues). They preserve the original JSON keys, values and nulls in those fields. Long descriptions and unrelated fields are omitted. The samples are historical observations. This test suite makes no authenticated requests to TVDB.

| Fixture | Published response and selection |
| --- | --- |
| [series-18.json](series-18.json) | [Report 18](https://github.com/thetvdb/v4-api/issues/18), extended series 390647 with the IMDb remote ID and English name translation. The post has an extra opening brace outside the envelope. |
| [series-301.json](series-301.json) | [Report 301](https://github.com/thetvdb/v4-api/issues/301), projected extended series 400879 response. The date comes from the extended record. The dedicated next-airing endpoint returned a different value. The harness wraps the selected fields in a success envelope. |
| [series-354.json](series-354.json) | [Report 354](https://github.com/thetvdb/v4-api/issues/354), series 454944 with an explicit null episode list. |
| [episodes-241.json](episodes-241.json) | [Report 241](https://github.com/thetvdb/v4-api/issues/241), the first two episodes from the first English official-order listing for series 70369. The post shows the data object directly. |
| [episode-364.json](episode-364.json) | [Report 364](https://github.com/thetvdb/v4-api/issues/364), episode 957331 with no ordering, text or runtime. |
| [movie-292.json](movie-292.json) | [Report 292](https://github.com/thetvdb/v4-api/issues/292), extended movie structure with a null studios array, release data and nested company IDs. Used for decoding only. |
| [search-136.json](search-136.json) | [Report 136](https://github.com/thetvdb/v4-api/issues/136), one series search item with German and French translations and the IMDb remote ID. |
| [failure-291.json](failure-291.json) | [Report 291](https://github.com/thetvdb/v4-api/issues/291), the first missing-record failure envelope. |

The [v4 schema](https://github.com/thetvdb/v4-api/blob/main/docs/swagger.yml) documents offset-based search and page-based series episodes. [Report 346](https://github.com/thetvdb/v4-api/issues/346) describes the difference between the base and translated episode shapes. [Report 138](https://github.com/thetvdb/v4-api/issues/138) documents stale pagination links.

The HTTP harness constructs its own envelopes, default-order pages, extra null fields, localized text and fault cases where needed. Those test inputs are synthetic. In particular, the series and movie background arrays, the invalid dates and the German and Turkish episode translations in the harness are test data.
