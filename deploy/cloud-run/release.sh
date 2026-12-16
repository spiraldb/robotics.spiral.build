#!/usr/bin/env bash
# Terraform owns the service spec and IAM. CI owns the image and traffic rollout.
set -euo pipefail
: "${GCP_PROJECT:?}"
: "${GCP_REGION:?}"
: "${GCP_CLOUD_RUN_SERVICE:?}"
: "${RELEASE_SHA:?}"
: "${RELEASE_IMAGE:?}"
if [[ $# -ne 0 ]]; then
  echo 'Usage: release.sh (the service must already be managed by Terraform)' >&2
  exit 1
fi
if ! [[ "$RELEASE_SHA" =~ ^[a-f0-9]{40}$ && "$RELEASE_IMAGE" =~ @sha256:[a-f0-9]{64}$ ]]; then
  echo 'A full commit SHA and immutable image digest are required.' >&2
  exit 1
fi
scope=(--project="$GCP_PROJECT" --region="$GCP_REGION" --quiet)
previous=$(gcloud run services describe "$GCP_CLOUD_RUN_SERVICE" "${scope[@]}" --format=json |
  python3 -c 'import json,sys; s=json.load(sys.stdin); r=[t["revisionName"] for t in s["status"]["traffic"] if t.get("percent")==100]; assert len(r)==1; print(r[0])')

# Let Cloud Run name the revision. Explicit names in the template prevent
# Terraform from updating its runtime configuration later.
gcloud run services update "$GCP_CLOUD_RUN_SERVICE" "${scope[@]}" \
  --image="$RELEASE_IMAGE" --no-traffic --update-labels="release-sha=$RELEASE_SHA"
revision=$(gcloud run services describe "$GCP_CLOUD_RUN_SERVICE" "${scope[@]}" --format='value(status.latestCreatedRevisionName)')
gcloud run services update-traffic "$GCP_CLOUD_RUN_SERVICE" "${scope[@]}" --set-tags="candidate=$revision"
candidate=$(gcloud run services describe "$GCP_CLOUD_RUN_SERVICE" "${scope[@]}" --format=json |
  python3 -c 'import json,sys; print(next(t["url"] for t in json.load(sys.stdin)["status"]["traffic"] if t.get("tag")=="candidate"))')
curl --fail --silent --show-error --max-time 30 "$candidate/health"
curl --fail --silent --show-error --max-time 30 "$candidate/" --output /dev/null
gcloud run services update-traffic "$GCP_CLOUD_RUN_SERVICE" "${scope[@]}" --to-revisions="$revision=100"
service_url=$(gcloud run services describe "$GCP_CLOUD_RUN_SERVICE" "${scope[@]}" --format='value(status.url)')
if ! curl --fail --silent --show-error --max-time 30 "$service_url/health"; then
  gcloud run services update-traffic "$GCP_CLOUD_RUN_SERVICE" "${scope[@]}" --to-revisions="$previous=100"
  exit 1
fi
gcloud run services update-traffic "$GCP_CLOUD_RUN_SERVICE" "${scope[@]}" --remove-tags=candidate
