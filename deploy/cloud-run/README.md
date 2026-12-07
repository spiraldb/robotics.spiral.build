# Robotics on Cloud Run

The code supports Cloud SQL PostgreSQL and a CI-driven Cloud Run deployment.
Production is still the Compute Engine VM until the cutover below is completed.
The approved cutover starts with an empty PostgreSQL database. Existing SQLite
state stays on the VM; users sign in again and recreate their local Studio state.

## Release flow

A successful push CI run on `main` triggers `.github/workflows/deploy.yml`.
The serialized job selects the newest main commit with passing CI, builds the
Nix image, publishes a commit tag, and deploys its resolved SHA-256 digest.
It never updates `latest`, and the application never polls an image registry.
The old VM therefore does not pick up these builds before cutover.

`release.sh` deploys a candidate revision with no serving traffic, checks its
`/healthz` (including a database ping) and web root, then directs traffic to that
exact revision. A failed service health check restores the previous revision.
Schema downgrades are not attempted. Changes incompatible with the serving
revision need a separate database migration before an ordinary rollout.

Studio currently owns active imports, project jobs, and connector streams inside
one process. Keep one serving instance with CPU always allocated, matching the
VM's behavior; this is not a claim that those jobs can move between instances.
A deployment closes old connections and stops that process's work. Schedule
cutover when imports/recordings are idle. The server handles Cloud Run's SIGTERM.

## One-time Google Cloud setup

Use project `spiraldb-robotics`, region `us-east4`, service
`spiral-robotics-studio`. Cloud Run and Cloud SQL Admin APIs have been enabled.
Cloud SQL `robotics-studio`, the `robotics` Artifact Registry repository, and
service accounts `robotics-runtime` and `robotics-deploy` have been created.
The PostgreSQL `studio` database/user and `studio-database-url` secret are ready.
GitHub environment `gcp` has the four variables below and one branch rule: `main`.
The remaining IAM bindings require an administrator; `grant-access.sh` contains
the exact resource-scoped grants. The repository is now
`spiraldb/robotics.spiral.build` (the old `spiral-robotics` URL redirects).

The following checklist documents the setup, including the pending IAM grants.

1. Create a PostgreSQL Cloud SQL instance and a dedicated `studio` database/user.
   Enable backups and point-in-time recovery. Do not reuse the VM's filesystem
   as a database volume. The PostgreSQL schema is applied on startup.
2. Create a dedicated runtime service account. Grant it Cloud SQL Client on this
   project and Secret Accessor on only the following secrets:
   `studio-database-url`, `openrouter-api-key`, `huggingface-token`, and
   `modal-service-token`. The last three already supply the VM.
3. Store the PostgreSQL URL as a new Secret Manager secret `studio-database-url`.
   Use the Cloud SQL socket, with a URL-encoded password:
   `postgresql://studio:PASSWORD@localhost/studio?host=/cloudsql/PROJECT:REGION:INSTANCE`.
   The socket is mounted by `--add-cloudsql-instances`; no public database CIDR
   or embedded password is needed. Never put the URL in a repository or job log.
4. Images are published to
   `us-east4-docker.pkg.dev/spiraldb-robotics/robotics/studio`. The dedicated
   repository avoids granting this deploy access to Spiral's shared registry.
5. Grant the dedicated deploy service account Artifact Registry Writer on that
   repository, Cloud Run Developer in this project, and Service Account User
   on the runtime account. Grant Workload Identity User on the deploy account
   only to `repo:spiraldb@119983202/robotics.spiral.build@1331312903:environment:gcp`, through the
   existing GitHub identity pool in `pyspiral-dev`. The environment admits only
   `main`; do not broaden that rule.
6. Create the GitHub environment `gcp`, restricted to `main`. Set:

| Variable | Value |
| --- | --- |
| `GCP_WORKLOAD_IDENTITY_PROVIDER` | `projects/733253205867/locations/global/workloadIdentityPools/github-actions/providers/github-actions` |
| `GCP_DEPLOY_SERVICE_ACCOUNT` | `robotics-deploy@spiraldb-robotics.iam.gserviceaccount.com` |
| `GCP_RUNTIME_SERVICE_ACCOUNT` | `robotics-runtime@spiraldb-robotics.iam.gserviceaccount.com` |
| `GCP_CLOUD_SQL_INSTANCE` | `spiraldb-robotics:us-east4:robotics-studio` |

The deploy job preserves application sign-in at `https://robotics.spiral.build`.
The Cloud Run endpoint and candidate URLs must permit unauthenticated HTTP; the
application still requires Spiral sign-in on its API routes. `/healthz` discloses
only a status code. For the initial service, an administrator runs `bash deploy/cloud-run/release.sh bootstrap`
with the four GCP variables above, `GCP_PROJECT=spiraldb-robotics`,
`GCP_REGION=us-east4`, `GCP_CLOUD_RUN_SERVICE=spiral-robotics-studio`,
`RELEASE_SHA` (full commit SHA), and `RELEASE_IMAGE` (tested image digest).
This explicit bootstrap mode configures public invocation and the same runtime
settings as subsequent releases. Keep the canonical domain on the VM until the
new service has been verified. Bootstrap is never selected automatically on a
failed service lookup. Automatic releases require an existing service.

For the approved fresh-database launch, skip data transfer. After merging a
passing main commit, explicitly dispatch the Deploy workflow on `main` with
`mode=bootstrap`, verify the candidate, then switch the domain. Ordinary releases
use `mode=release` or run automatically after CI.

## Optional transfer of the VM's existing data

The source is `spiral-robotics-studio`, zone `us-east4-a`. Its Compose directory is
`/opt/spiral-robotics-studio`; its named volume is
`spiral-robotics-studio_studio-state`. Verify the volume using `docker inspect`
before copying. The database is `studio.sqlite3` in that volume.

1. Confirm users have finished active imports, training uploads, and recordings.
2. Through IAP SSH, stop `studio-update.timer` and wait for any running
   `studio-update.service` to finish. Stop the `studio` Compose service, leaving
   the old image, volume, VM and disk backups intact.
3. Make a SQLite backup of the stopped database. Do not copy a live main file
   without its WAL. Keep the backup private: it contains browser refresh tokens.
   Copy it through the authorized SSH connection, not serial-console output.
4. Connect to the destination through Cloud SQL Auth Proxy for the local import;
   set `SPIRAL_ROBOTICS_DATABASE_URL` to that proxy connection in the environment.
   Run the migration from this release:

   ```sh
   cargo run --locked -p spiral-robotics-storage \
     --bin studio-migrate-postgres -- /private/path/studio-backup.sqlite3
   ```

   The tool migrates the backup to the current SQLite schema before reading it.
   It copies all eleven server-state tables in foreign-key order, including
   sessions, connector token hashes and pending upload bytes. Destination writes
   are atomic. A failed import leaves no partial data; a repeated successful
   import is refused because the destination is no longer empty.
5. Verify row counts, sign-in/session continuity, saved curations, pending uploads,
   dataset listing, and portable project export/import on the candidate revision.
6. Configure HTTPS routing for `robotics.spiral.build` to Cloud Run and then switch
   DNS/origin. Keep the registered OAuth callback unchanged. Verify the canonical
   hostname after cutover. Retain the stopped VM and backup until acceptance.

Before accepting new writes, rollback can restore the old routing and restart
the old Compose service. After PostgreSQL accepts writes, switching back to the
old SQLite file would lose those writes; do not do that without a data recovery
plan. This transfer tool intentionally does not synchronize two active databases.

## Verification

Native storage and backend tests cover the existing SQLite behavior. The CI
PostgreSQL service runs the actual migration and portable snapshot test:

```sh
ROBOTICS_TEST_POSTGRES_URL=postgres://USER:PASSWORD@localhost:5432/EMPTY_DATABASE \
  cargo test -p spiral-robotics-storage --lib --locked \
  postgres_import_preserves_state_and_portable_snapshots -- --ignored
```

Use a new, empty test database; the test deliberately leaves its records in place.
Frontend WASM tests remain in CI. Run `actionlint`, `python3 deploy/cloud-run/test_release.py`, and
`bash -n deploy/cloud-run/release.sh` when changing the deploy workflow.

## Canonical hostname routing

`deploy/cloudflare/worker.js` forwards `robotics.spiral.build/*` to the Cloud Run
service without buffering bodies or following redirects. Cookies, paths, query
strings, and WebSocket upgrades pass through. The existing proxied DNS record
stays in place; the Worker route takes precedence over the old Tunnel origin.

After verifying the public Cloud Run URL and its sign-in response, apply the route:

```sh
npx wrangler deploy --config deploy/cloudflare/wrangler.jsonc
```

Verify `/healthz`, the web page, and sign-in at the canonical hostname. Only then
stop the old VM, preserving its disk. To restore routing before new writes, remove
this Worker route and start the VM. Do not delete the DNS record while this route
is in use.

## Repair the original federation binding

The first setup used GitHub's legacy subject format. This repository uses the
immutable subject confirmed by `gh api repos/spiraldb/robotics.spiral.build/actions/oidc/customization/sub`.
The image built successfully, but token exchange failed before image publication.
An IAM administrator must add the corrected binding, then remove the obsolete one:

```sh
gcloud iam service-accounts add-iam-policy-binding \
  robotics-deploy@spiraldb-robotics.iam.gserviceaccount.com \
  --project=spiraldb-robotics \
  --member='principal://iam.googleapis.com/projects/733253205867/locations/global/workloadIdentityPools/github-actions/subject/repo:spiraldb@119983202/robotics.spiral.build@1331312903:environment:gcp' \
  --role=roles/iam.workloadIdentityUser --condition=None

gcloud iam service-accounts remove-iam-policy-binding \
  robotics-deploy@spiraldb-robotics.iam.gserviceaccount.com \
  --project=spiraldb-robotics \
  --member='principal://iam.googleapis.com/projects/733253205867/locations/global/workloadIdentityPools/github-actions/subject/repo:spiraldb/robotics.spiral.build:environment:gcp' \
  --role=roles/iam.workloadIdentityUser --condition=None
```

Retry the bootstrap run after this change. Its initial public invocation setting
also requires an administrator with `run.services.setIamPolicy`; the deploy
account deliberately has only Cloud Run Developer. Once the service exists, an
administrator can apply that one-time setting:

```sh
gcloud run services update spiral-robotics-studio \
  --project=spiraldb-robotics --region=us-east4 --no-invoker-iam-check
```
