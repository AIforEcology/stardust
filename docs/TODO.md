# To do

Open work for Project Stardust. Recurring items come first, then one-off tasks. Tick items off in the pull request that completes them. Anyone running their own Core can use the recurring items as an operations checklist.

## Recurring

### Weekly: review the tech operations fee

**When:** every week, at the start of the week. **Owner:** AIforE operations.

The tech operations fee ([middleware README](../middleware/README.md#tech-operations-fee)) must be seen to cover operating costs, and no more than needed. Review it weekly so the rate follows real costs and order volume.

1. **Update the budget.** Check that `STARDUST_OPERATING_COST_MONTHLY_USD` still matches actual monthly costs: hosting, software, provider vetting and verification time.
2. **Get last week's report:**

   ```bash
   curl -s -H "X-Stardust-Admin-Token: $STARDUST_ADMIN_TOKEN" \
     "http://127.0.0.1:8080/v1/admin/fees?since=$(date -u -v-7d +%Y-%m-%dT00:00:00Z)"
   ```

   (On Linux, use `date -u -d '7 days ago' +%Y-%m-%dT00:00:00Z`.)
3. **Read it.**
   - `coverage_pct`: the share of the week's operating budget that fees covered.
   - `orders`, `provider_payouts_usd` and `fees_usd`: volume and income.
   - `failed_orders`: look into any.
4. **Decide.**
   - **Keep** the rate if coverage is between 90% and 110%, or there are too few orders to judge.
   - **Consider lowering it** if coverage has been above 110% for four weeks running.
   - **Consider raising it** if coverage has been below 90% for four weeks running.
   - Change the rate only for a trend, not for a single week. Stability is easier on subscribers.
5. **Apply a change**, if any.
   - Set `STARDUST_TECH_OPS_FEE_PCT` in the Core's configuration. On the macOS service, that's `service.env`; then re-run `middleware/scripts/install-macos-service.sh`.
   - Quotes already issued keep their rate, and past orders never change.
   - Confirm that `GET /v1/fees/terms` shows the new rate.
6. **Log the review** in the table below, even when nothing changes.

| Week of | Orders | Fees (USD) | Coverage | Rate | Decision |
|---|---|---|---|---|---|
| 2026-09-21 | 0 | 0.00 | n/a | 8% | Keep. No orders yet; budget not set |

## One-off

### Hosting

- [x] Finish standing up the Oracle instance and DNS for core.aifore.org (done 2026-10-30: live at https://core.aifore.org, [deploy README](../deploy/README.md))
- [ ] Confirm that the deployment test key was revoked (check 6 on the status sheet is still open). From the server, list keys with `GET /v1/admin/keys` and check that the test key shows as revoked

### Decisions

- [ ] **Counsel review of the fee structure.** Confirm with counsel the tech operations fee invoiced under a technology-services agreement, and its unrelated-business-income treatment ([operating model](architecture/impact-credits.md#operating-model-technology-and-connection-not-financial-brokerage)).
- [ ] **Receipts for fee payers (with counsel and AIforE's accountant).** The tech operations fee pays for a service, so it isn't a charitable contribution. Fee payers get a **payment receipt or invoice**, which doesn't state the fee is tax deductible (a business may still deduct it as an expense). **Donations** (§18) get the IRS written acknowledgment: required for gifts of $250 or more, and it states whether anything was received in return. Confirm before building receipts into Core.
- [ ] **Set the operating budget.** Set `STARDUST_OPERATING_COST_MONTHLY_USD` so the weekly review has a coverage figure.

### Data Center Intelligence (DCI): gates before any footprint goes live

The Phase 1 prototype is built ([`intel/`](../intel/README.md)) and Core can load a footprint (`STARDUST_FOOTPRINT_FILE`, [middleware README](../middleware/README.md#provider-footprints-dci)). It stays off: `deploy/` must not set `STARDUST_FOOTPRINT_FILE`, and no footprint, registry extract or report is published, until both gates below are cleared (DCI spec v0.1, Roadmap).

- [ ] **Board sign-off of the allocation method.** The board approves how each provider's compute is split across facilities ([`intel/data/allocations.json`](../intel/data/allocations.json): estimated weights, each with a rationale and sources, and undisclosed compute kept on the national grid), who signs off, and how often the weights are revisited (proposed: quarterly, and on any new site announcement).
- [ ] **Counsel review of right of reply.** Counsel reviews the right-of-reply process before claims about named companies' sites are published: operators get 14 days to correct or add sources before a facility record is first published or materially changed, and their response is recorded as a source.
- [ ] **Then turn it on.** Once both are done: pin ledger `facility_id`s in the allocations file (the footprint notes which searches to pin), fetch the missing state grids with `stardust-intel eia-state` (NY, MS, PA, TX at least), build the footprint on the server, and set `STARDUST_FOOTPRINT_FILE` in `deploy/`. That change needs its own PR.

### Build (spec v1.2 plan, [impact-credits.md](architecture/impact-credits.md))

- [ ] Step 1: contract tests
- [ ] Step 2: measure all five dimensions
- [ ] Step 3: Net Impact Ledger (read-only)
- [ ] Step 4: provider categories (REN, WRR, HRC, RCY)
- [ ] First connector: CarbonPlan OffsetsDB, to verify carbon retirements (read-only)

### Build (spec v1.4 plan)

Time-of-use, embodied carbon and hardware lifecycle ([time-embodied-lifecycle.md](architecture/time-embodied-lifecycle.md)):

- [ ] T1: record the grid signal type and source (`GSG`) on each event
- [ ] T2: live grid intensity through a grid-signal adapter (decide marginal or average as the default)
- [ ] T3: job records and load-shift savings (`SLK`, `GFW`, `D-LSS`, `D-CRU`)
- [ ] T4: time-of-use tariffs (`TOU`, `TRT`, `D-LSC`)
- [ ] E1: device-level embodied carbon (`EMB`; shared with impact-credits step 2)
- [ ] E2: component-level embodied carbon (`EMC`, `D-EMH`, `D-LXS`)
- [ ] L1: asset store, with import from Redfish or CSV
- [ ] L2: lifecycle updates, with propose and confirm, and an audit log
- [ ] L3: hardware circularity rate (`D-CIR`)
- [ ] O1: emit the planned OTel attributes, and propose the neutral names upstream

MCP interface ([mcp.md](architecture/mcp.md)):

- [x] Decide where the MCP servers live: a new `mcp/` package
- [x] Approve an MCP SDK dependency: the official `mcp` Python SDK 2.x (needs Python 3.10+)
- [x] M1: subscriber API keys with §23.6 scopes, and tenant isolation on Core's reads
- [ ] Keys on ingestion and remediation endpoints, stamping the key's organization on events
- [x] M2a: Subscriber reporting server, first tools, with Core keys as bearer tokens
- [ ] Choose an OAuth provider for the MCP servers
- [ ] M2b: OAuth sign-in for the reporting server
- [ ] M3: Provider insights server, first tools
- [ ] M4: remaining reporting tools, as Core gains the data
- [ ] M5: Operator lifecycle server (after L1)
- [ ] M6: submit the reporting server to connector directories

Spec:

- [ ] §22.5: change "purchases from Provider inventory" to "the Subscriber purchases from the Provider" ([operating model](architecture/impact-credits.md#operating-model-technology-and-connection-not-financial-brokerage))
- [ ] §21.7.1: the table's last column is headed "Applies To", but the `D-LSS`, `D-LSC` and `D-CRU` rows hold a confidence value ("Modeled"). Fix the heading or the values, then re-export `schema/`

### Native clients ([native-clients.md](architecture/native-clients.md))

- [x] Phase 0: spec, shared Rust core (`subscriber-client/native/`), diagnostic CLI, shared adapter file, conformance vectors in the extension, SDK and core
- [ ] Phase 1: measured usage on desktop
  - [x] Local gateway: Anthropic, OpenAI, Gemini, Ollama, with streaming (`stargrain-gateway`, `stargrain gateway`)
  - [x] OTLP/JSON receiver for Claude Code's `claude_code.api_request`
  - [x] Desktop app (Tauri): tray badge, panel, gateway switch; CI builds on Windows, macOS and Linux
  - [ ] Check Claude Code's event attribute names against a live export
  - [ ] Codex CLI and Gemini CLI telemetry (confirm their event names first)
  - [ ] OTLP protobuf (Claude Code's default protocol)
  - [ ] Run the desktop app on real Windows and macOS machines; check the tray and menu-bar badge
  - [ ] Signed installers in a release workflow (needs the signing accounts)
  - [ ] Core: let `POST /v1/installs` say which client registered
- [ ] Phase 2: accessibility capture for Claude and ChatGPT desktop apps (macOS, Windows); Claude Desktop MCP bundle
- [ ] Phase 3: Android app (store and full builds), share target, widget; install linking in Core
- [ ] Phase 4: iPhone and iPad: Safari Web Extension, share extension, widgets
- [ ] Phase 5 (provisional): Linux AT-SPI capture; `.deb` for Ubuntu and Debian, AppImage, Flatpak
- [x] Decide the open questions in native-clients.md §12 (decided 2026-11-30; recorded in §12)
- [ ] Spec v1.8: add the `native_app` source layer (spec, schema export, Core), before Phase 2
- [ ] Core: install pairing and recovery codes (Phase 3)
- [ ] Signing accounts: Apple Developer Program (with the nonprofit fee waiver), Google Play organization account, Windows code signing; check Edge Add-ons. Done: D-U-N-S, Microsoft Store. Submitted: Chrome Web Store
- [ ] Browser extension: send no `user_id` with a key (Core sets it from the key). Today, after a Core reset, the retried event still names the old user and Core refuses it (403), so one event is lost. The native core already does this

### Testing and fixes

- [ ] Long-running test of the scheduled pricing refresh (`STARDUST_PRICING_REFRESH=<hours>`)
- [ ] Browser extension:
  - [ ] Confirm the streaming marker on ChatGPT and Gemini
  - [ ] Fix Gemini's ~3% output overcount from source chips
  - [ ] Fix the stale running total after a missed turn
