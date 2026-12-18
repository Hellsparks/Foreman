#!/usr/bin/env bash
# Read-only, signed-out probe of a Printables download (doc 24): no cookies, no token,
# Foreman's own user agent, three requests about a second apart. Prints what the API
# answers for (1) the model's file list with every path field it offers, (2) the
# getDownloadLink mutation without any token, (3) a HEAD of a guessed public media URL.
#
#   bash scripts/printables-anon-probe.sh [print-id] [file-id]
set -uo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
id="${1:-359285}"; file="${2:-1760366}"
out="$root/.dev-logs/scratch/printables-probe"; mkdir -p "$out"
ua="Foreman/probe"
gql() { curl -s -m 20 -A "$ua" -H 'content-type: application/json' -o "$out/$1.json" -w "%{http_code}" \
  -d "$2" https://api.printables.com/graphql/; }

echo "1) file list (signed out)"
q='query D($id: ID!) { print(id: $id) { id name stls { id name fileSize filePreviewPath } } }'
code="$(gql detail "$(jq -nc --arg q "$q" --arg id "$id" '{query:$q,variables:{id:$id}}')")"
echo "   HTTP $code"; jq -c '(.errors // [] | map(.message)), (.data.print.stls // [])[0:3]' "$out/detail.json" | cut -c1-400
sleep 1.2

echo "2) getDownloadLink (signed out, no Turnstile token)"
m='mutation PrintablesDownload($printId: ID!, $files: [DownloadFileInput!]) { getDownloadLink(printId: $printId, source: model_detail, files: $files) { ok errors { field messages code } output { files { id link fileType } } } }'
code="$(gql download "$(jq -nc --arg q "$m" --arg id "$id" --arg f "$file" '{query:$q,variables:{printId:$id,files:[{fileType:"stl",ids:[$f]}]}}')")"
echo "   HTTP $code"; jq -c '.errors // .data' "$out/download.json" | cut -c1-600
sleep 1.2

echo "3) a model file under media.printables.com (preview path → file?)"
p="$(jq -r '(.data.print.stls // [])[] | select(.id=="'"$file"'") | .filePreviewPath // empty' "$out/detail.json")"
if [ -n "$p" ]; then
  echo "   preview path: $p"
  curl -s -m 20 -A "$ua" -o /dev/null -I -w "   HEAD https://media.printables.com/$p → HTTP %{http_code} %{content_type}\n" "https://media.printables.com/$p"
else
  echo "   no preview path in the answer"
fi
