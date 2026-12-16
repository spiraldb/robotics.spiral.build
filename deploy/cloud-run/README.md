# Robotics releases

[Infra PR #247](https://github.com/spiraldb/infra/pull/247) provisions the
`robotics` Cloud Run service in `spiral-build`. The project shares one Google
HTTPS load balancer across registered subdomains. The Robotics image repository,
deployment and runtime identities, secrets and PostgreSQL instance are dedicated
to this app. Apply the infrastructure before merging the release workflow.

A passing push CI run on `main` triggers `.github/workflows/deploy.yml` through
the main-only `gcp` environment. It publishes an immutable image digest and calls
`release.sh`. The script updates only the image and release label, lets Cloud Run
name the revision, attaches a candidate traffic tag, probes `/health` and `/`,
and promotes that exact revision. A failed serving health check restores the
previous revision. Terraform ignores images and traffic, and owns all other
service settings. There is no registry polling and no implicit bootstrap mode.

Set `GCP_WORKLOAD_IDENTITY_PROVIDER` on the main-only `gcp` environment.
The workflow uses `robotics-deploy@spiral-build.iam.gserviceaccount.com`.
The application uses fresh PostgreSQL storage. Neither the old PostgreSQL
instance nor SQLite on the old VM is migrated. Leave DNS on the VM until
the first healthy release, then follow the [cutover instructions](https://github.com/spiraldb/infra/blob/develop/docs/robotics-cloud-run.md).
CI probes tagged and serving revisions directly via `run.app`.

Validate release changes with `python3 deploy/cloud-run/test_release.py`,
`bash -n deploy/cloud-run/release.sh`, and `actionlint`. Native and WASM tests
continue to run in CI.
