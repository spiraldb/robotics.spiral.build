#!/usr/bin/env bash
# Run once as a project IAM administrator, after creating the two service accounts
# and the database URL secret. This script never grants permissions to a human.
set -euo pipefail
project=spiraldb-robotics
runtime="robotics-runtime@$project.iam.gserviceaccount.com"
deploy="robotics-deploy@$project.iam.gserviceaccount.com"

gcloud projects add-iam-policy-binding "$project" \
  --member="serviceAccount:$runtime" --role=roles/cloudsql.client \
  --condition=None --quiet --format=none
for secret in studio-database-url openrouter-api-key huggingface-token modal-service-token; do
  gcloud secrets add-iam-policy-binding "$secret" --project="$project" \
    --member="serviceAccount:$runtime" --role=roles/secretmanager.secretAccessor \
    --condition=None --quiet --format=none
done
gcloud artifacts repositories add-iam-policy-binding robotics \
  --project="$project" --location=us-east4 \
  --member="serviceAccount:$deploy" --role=roles/artifactregistry.writer \
  --condition=None --quiet --format=none
gcloud projects add-iam-policy-binding "$project" \
  --member="serviceAccount:$deploy" --role=roles/run.developer \
  --condition=None --quiet --format=none
gcloud iam service-accounts add-iam-policy-binding "$runtime" --project="$project" \
  --member="serviceAccount:$deploy" --role=roles/iam.serviceAccountUser \
  --condition=None --quiet --format=none
# GitHub uses immutable owner/repository IDs in this repository's OIDC subject.
# This subject is only issued to this repository's protected gcp environment.
# Configure that environment to admit only main before granting this binding.
gcloud iam service-accounts add-iam-policy-binding "$deploy" --project="$project" \
  --member='principal://iam.googleapis.com/projects/733253205867/locations/global/workloadIdentityPools/github-actions/subject/repo:spiraldb@119983202/robotics.spiral.build@1331312903:environment:gcp' \
  --role=roles/iam.workloadIdentityUser --condition=None --quiet --format=none
