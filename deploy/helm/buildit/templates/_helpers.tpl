{{- define "buildit.quoteList" -}}
{{- $items := list -}}
{{- range . -}}
{{- $items = append $items (quote .) -}}
{{- end -}}
{{- join ", " $items -}}
{{- end -}}
