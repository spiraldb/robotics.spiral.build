#!/usr/bin/env bash
# Roll out an exact image digest after CI; no registry polling or latest tag.
set -euo pipefail
: "${GCP_PROJECT:?}"
: "${GCP_REGION:?}"
: "${GCP_CLOUD_RUN_SERVICE:?}"
: "${GCP_RUNTIME_SERVICE_ACCOUNT:?}"
: "${GCP_CLOUD_SQL_INSTANCE:?}"
: "${RELEASE_SHA:?}"
: "${RELEASE_IMAGE:?}"
if ! [[ "$RELEASE_SHA" =~ ^[a-f0-9]{40}$ && "$RELEASE_IMAGE" =~ @sha256:[a-f0-9]{64}$ ]]; then
  echo 'A full commit SHA and immutable image digest are required.' >&2
  exit 1
fi

scope=(--project="$GCP_PROJECT" --region="$GCP_REGION" --quiet)
case "${1:-release}" in
  release)
    previous=$(gcloud run services describe "$GCP_CLOUD_RUN_SERVICE" "${scope[@]}" --format=json |
      python3 -c 'import json,sys; s=json.load(sys.stdin); r=[t["revisionName"] for t in s["status"]["traffic"] if t.get("percent")==100]; assert len(r)==1; print(r[0])')
    suffix="r${GITHUB_RUN_ID:?}-${GITHUB_RUN_ATTEMPT:?}"
    traffic=(--no-traffic)
    ;;
  bootstrap)
    # Explicit first deployment only; the canonical domain must still point at the VM.
    previous=
    suffix="bootstrap-${RELEASE_SHA:0:12}"
    traffic=()
    ;;
  *) echo 'Usage: release.sh [release|bootstrap]' >&2; exit 1 ;;
esac
revision="$GCP_CLOUD_RUN_SERVICE-$suffix"

gcloud run deploy "$GCP_CLOUD_RUN_SERVICE" "${scope[@]}" \
  --image="$RELEASE_IMAGE" --revision-suffix="${revision#"$GCP_CLOUD_RUN_SERVICE-"}" \
  ${traffic[@]+"${traffic[@]}"} --tag=candidate --port=8080 \
  --service-account="$GCP_RUNTIME_SERVICE_ACCOUNT" \
  --add-cloudsql-instances="$GCP_CLOUD_SQL_INSTANCE" \
  --update-secrets=SPIRAL_ROBOTICS_DATABASE_URL=studio-database-url:latest,OPENROUTER_API_KEY=openrouter-api-key:latest,HF_TOKEN=huggingface-token:latest,MODAL_SERVICE_TOKEN=modal-service-token:latest \
  --update-env-vars=SPIRAL_ROBOTICS_PUBLIC_URL=https://robotics.spiral.build \
  --update-labels="release-sha=$RELEASE_SHA" \
  --cpu=4 --memory=16Gi --min=1 --max=1 --no-cpu-throttling --timeout=3600 \
  --startup-probe=httpGet.path=/healthz,httpGet.port=8080,periodSeconds=5,failureThreshold=24
if [[ "${1:-release}" == bootstrap ]]; then
  gcloud run services update "$GCP_CLOUD_RUN_SERVICE" "${scope[@]}" --no-invoker-iam-check
fi
candidate=$(gcloud run services describe "$GCP_CLOUD_RUN_SERVICE" "${scope[@]}" --format=json |
  python3 -c 'import json,sys; print(next(t["url"] for t in json.load(sys.stdin)["status"]["traffic"] if t.get("tag")=="candidate"))')
curl --fail --silent --show-error --max-time 30 "$candidate/healthz"
curl --fail --silent --show-error --max-time 30 "$candidate/" --output /dev/null
gcloud run services update-traffic "$GCP_CLOUD_RUN_SERVICE" "${scope[@]}" --to-revisions="$revision=100"
service_url=$(gcloud run services describe "$GCP_CLOUD_RUN_SERVICE" "${scope[@]}" --format='value(status.url)')
if ! curl --fail --silent --show-error --max-time 30 "$service_url/healthz"; then
  if [[ -n "$previous" ]]; then
    gcloud run services update-traffic "$GCP_CLOUD_RUN_SERVICE" "${scope[@]}" --to-revisions="$previous=100"
  fi
  exit 1
fi
gcloud run services update-traffic "$GCP_CLOUD_RUN_SERVICE" "${scope[@]}" --remove-tags=candidate
