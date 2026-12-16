# Robotics releases

Infrastructure is owned by Terraform in `spiraldb/infra`:

- `robotics-cloud-run.tf`: existing Cloud Run, Cloud SQL, database/user, registry,
  service accounts, database secret metadata, runtime/deploy IAM, and public invocation.
- `robotics-lb.tf`: the global Google HTTPS load balancer and serverless NEG for
  `robotics.spiral.build`.
- `docs/robotics-cloud-run.md`: adoption, CI bootstrap, and ordered cutover.

Changes to infrastructure go through that repository's plan/apply workflow.
Do not create resources, change runtime flags, or grant IAM from
this application repository. Secret payloads stay in Secret Manager.

A passing push CI run on `main` triggers `.github/workflows/deploy.yml` through
the main-only `gcp` environment. It publishes an immutable image digest and calls
`release.sh`. The script updates only the image and release label, lets Cloud Run
name the revision, attaches a candidate traffic tag, probes `/health` and `/`,
and promotes that exact revision. A failed serving health check restores the
previous revision. Terraform ignores images and traffic, and owns all other
service settings. There is no registry polling and no implicit bootstrap mode.

Required environment variables are `GCP_WORKLOAD_IDENTITY_PROVIDER` and
`GCP_DEPLOY_SERVICE_ACCOUNT`; project, region, and service are in the workflow.
The existing `GCP_RUNTIME_SERVICE_ACCOUNT` and `GCP_CLOUD_SQL_INSTANCE` environment
variables are no longer used by deployment.

The approved cutover starts with an empty PostgreSQL database. The existing
SQLite database remains on the VM and is not imported. The hostname stays on the
VM until the first healthy release and the DNS switch to the reserved load
balancer IP. CI probes the candidate and serving revisions directly via `run.app`. Users sign in again afterward.

Validate release changes with `python3 deploy/cloud-run/test_release.py`,
`bash -n deploy/cloud-run/release.sh`, and `actionlint`. Native and WASM tests
continue to run in CI.
