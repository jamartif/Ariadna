#!/usr/bin/env bash
#
# Recoge, en solo lectura, el contexto de una pull request de Azure DevOps para
# verificar el cliente y «Revisar con IA» cuando Javier ceda un PAT.
#
# Uso:
#   AZDO_ORG=mi-org AZDO_PROJECT=Proyecto AZDO_REPO=repo AZDO_PR=123 \
#   AZDO_PAT='...' bash scripts/verificar-azure-devops.sh
#
# El PAT se pasa a curl por stdin (config temporal), nunca por argv ni se escribe.
# No crea hilos, no vota, no completa PRs ni cambia estados. Códigos 401/403 se
# registran y el script continúa para poder comprobar la degradación por scopes.

set -uo pipefail

die() {
  echo "ERROR: $*" >&2
  exit 2
}

need() {
  command -v "$1" >/dev/null 2>&1 || die "falta «$1»"
}

need curl
need jq
need node

for name in AZDO_ORG AZDO_PROJECT AZDO_REPO AZDO_PR AZDO_PAT; do
  [ -n "${!name:-}" ] || die "define $name"
done

case "$AZDO_PAT" in
  *$'\n'* | *$'\r'* | *'"'* | *\\*)
    die "el PAT contiene caracteres no válidos para la configuración de curl"
    ;;
esac

enc() {
  node -e 'process.stdout.write(encodeURIComponent(process.argv[1]))' "$1"
}

ORG="$(enc "$AZDO_ORG")"
PROJECT="$(enc "$AZDO_PROJECT")"
REPO="$(enc "$AZDO_REPO")"
PR="$AZDO_PR"
API="https://dev.azure.com/$ORG"
REPO_API="$API/$PROJECT/_apis/git/repositories/$REPO"
OUT="${AZDO_OUT:-artifacts/azure-devops-pr-$PR}"
umask 077
mkdir -p "$OUT"

request() {
  local name="$1" url="$2" code rc
  code="$(
    printf 'user = ":%s"\nsilent\nshow-error\n\n' "$AZDO_PAT" |
      curl --config - -g --max-time 30 --connect-timeout 10 \
        -H 'Accept: application/json' -o "$OUT/$name.json" -w '%{http_code}' "$url"
  )"
  rc=$?
  printf '%s\n' "$code" >"$OUT/$name.http"
  if [ "$rc" -ne 0 ]; then
    echo "ERROR  $name (red/TLS, código de salida $rc)"
  elif [[ "$code" =~ ^2 ]]; then
    echo "OK     $name (HTTP $code)"
  else
    echo "AVISO  $name (HTTP $code; se conserva el cuerpo de error)"
  fi
}

echo "== Azure DevOps PR #$PR (solo lectura)"
echo "== Salida: $OUT"

request connectionData "$API/_apis/connectionData?api-version=7.1-preview.1"
request pr "$REPO_API/pullrequests/$PR?api-version=7.1"
request commits "$REPO_API/pullrequests/$PR/commits?\$top=100&api-version=7.1"
request iterations "$REPO_API/pullrequests/$PR/iterations?api-version=7.1"
request changes "$REPO_API/pullrequests/$PR/iterations/1/changes?\$top=100&api-version=7.1"
request threads "$REPO_API/pullrequests/$PR/threads?api-version=7.1"
request statuses "$REPO_API/pullrequests/$PR/statuses?api-version=7.1"

PROJECT_ID="$(jq -r '.repository.project.id // empty' "$OUT/pr.json" 2>/dev/null)"
if [ -n "$PROJECT_ID" ]; then
  ARTIFACT="vstfs:///CodeReview/CodeReviewId/$PROJECT_ID/$PR"
  request policies "$API/$PROJECT/_apis/policy/evaluations?artifactId=$(enc "$ARTIFACT")&api-version=7.1-preview.1"
fi

LAST_ITER="$(jq -r '[.value[]?.id] | max // empty' "$OUT/iterations.json" 2>/dev/null)"
if [ -n "$LAST_ITER" ] && [ "$LAST_ITER" != "1" ]; then
  request "changes-iter-$LAST_ITER" "$REPO_API/pullrequests/$PR/iterations/$LAST_ITER/changes?\$top=100&api-version=7.1"
fi

BRANCH="$(enc "refs/pull/$PR/merge")"
request builds "$API/$PROJECT/_apis/build/builds?branchName=$BRANCH&reasonFilter=pullRequest&queryOrder=queueTimeDescending&\$top=20&api-version=7.1"
jq -r '.value[]?.id' "$OUT/builds.json" 2>/dev/null | head -3 | while IFS= read -r build; do
  [ -n "$build" ] || continue
  request "build-$build" "$API/$PROJECT/_apis/build/builds/$build?api-version=7.1"
  request "build-$build-timeline" "$API/$PROJECT/_apis/build/builds/$build/timeline?api-version=7.1"
done

WORK_ITEMS="$(jq -r '[.workItems[]?.id] | join(",")' "$OUT/pr.json" 2>/dev/null)"
if [ -n "$WORK_ITEMS" ]; then
  request workitems "$API/$ORG/_apis/wit/workitems?ids=$WORK_ITEMS&fields=System.Title,System.WorkItemType,System.State,System.Description,Microsoft.VSTS.Common.AcceptanceCriteria&api-version=7.1"
fi

echo
echo "Resumen legible:"
printf '  PR: '; jq -r '"\(.pullRequestId) \(.title) [\(.status)]"' "$OUT/pr.json" 2>/dev/null || echo "no disponible"
printf '  usuario: '; jq -r '.authenticatedUser.providerDisplayName // .authenticatedUser.id // "no disponible"' "$OUT/connectionData.json" 2>/dev/null
printf '  políticas: '; jq -r '.value | length' "$OUT/policies.json" 2>/dev/null || echo "no disponible"
printf '  builds: '; jq -r '.value | length' "$OUT/builds.json" 2>/dev/null || echo "no disponible"
printf '  estados: '; jq -r '.value | length' "$OUT/statuses.json" 2>/dev/null || echo "no disponible"
printf '  hilos: '; jq -r '.value | length' "$OUT/threads.json" 2>/dev/null || echo "no disponible"

echo
echo "No se ha enviado ninguna escritura. Rellena la tabla de docs/verificacion-azure-devops.md."
