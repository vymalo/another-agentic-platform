{{/* Names and labels. Objects are named <fullname> or <fullname>-<part>. */}}
{{- define "aap.name" -}}
{{- default .Chart.Name .Values.nameOverride | trunc 63 | trimSuffix "-" -}}
{{- end -}}

{{- define "aap.fullname" -}}
{{- if .Values.fullnameOverride -}}
{{- .Values.fullnameOverride | trunc 63 | trimSuffix "-" -}}
{{- else -}}
{{- $name := default .Chart.Name .Values.nameOverride -}}
{{- if contains $name .Release.Name -}}
{{- .Release.Name | trunc 63 | trimSuffix "-" -}}
{{- else -}}
{{- printf "%s-%s" .Release.Name $name | trunc 63 | trimSuffix "-" -}}
{{- end -}}
{{- end -}}
{{- end -}}

{{- define "aap.selectorLabels" -}}
app.kubernetes.io/name: {{ include "aap.name" . }}
app.kubernetes.io/instance: {{ .Release.Name }}
{{- end -}}

{{- define "aap.labels" -}}
{{ include "aap.selectorLabels" . }}
app.kubernetes.io/version: {{ .Chart.AppVersion | quote }}
app.kubernetes.io/managed-by: {{ .Release.Service }}
app.kubernetes.io/part-of: another-agentic-platform
helm.sh/chart: {{ printf "%s-%s" .Chart.Name .Chart.Version | replace "+" "_" | trunc 63 | trimSuffix "-" }}
{{- end -}}

{{/* repository:tag, plus @digest when there is one. */}}
{{- define "aap.image" -}}
{{- $i := .Values.image -}}
{{- $tag := required "image.tag is required" $i.tag -}}
{{- if $i.digest -}}
{{- printf "%s:%s@%s" (required "image.repository is required" $i.repository) $tag $i.digest -}}
{{- else -}}
{{- printf "%s:%s" (required "image.repository is required" $i.repository) $tag -}}
{{- end -}}
{{- end -}}

{{/* The primary namespace the operator watches: watchNamespace, else the first of watchNamespaces, else the release's. It is where the
run-pods settings ConfigMap, the cluster-scoped policy and the PriorityClass are named from, and what the API's defaults.namespace must
be. A watchNamespaces that is not a list is left to aap.validate to refuse by name: `index` on a map would fail here first with a raw
reflect error, before the template that runs the checks. */}}
{{- define "aap.watchNamespace" -}}
{{- if .Values.watchNamespace -}}
{{- .Values.watchNamespace -}}
{{- else if and .Values.watchNamespaces (kindIs "slice" .Values.watchNamespaces) -}}
{{- index .Values.watchNamespaces 0 -}}
{{- else -}}
{{- .Release.Namespace -}}
{{- end -}}
{{- end -}}

{{/* Every namespace the operator watches, as a JSON list: watchNamespaces, else the one of aap.watchNamespace. The Role and
RoleBinding, and the run pods' Role, are rendered in each. Helm's fromJsonArray turns a JSON error into a one-element list, so a
value that is not a list is left to aap.validate to refuse by name. */}}
{{- define "aap.watchNamespaces" -}}
{{- if and .Values.watchNamespaces (kindIs "slice" .Values.watchNamespaces) -}}
{{- toJson .Values.watchNamespaces -}}
{{- else -}}
{{- toJson (list (include "aap.watchNamespace" .)) -}}
{{- end -}}
{{- end -}}

{{/* A namespace name as a YAML scalar: quoted when YAML 1.1 would read it as a boolean, a null or a number (on, no, 2024, 0x1f),
plain otherwise. A DNS label may be any of those, and `namespace: on` is the boolean true to the API server, not a name. */}}
{{- define "aap.namespaceScalar" -}}
{{- if regexMatch "^(?i:y|yes|n|no|true|false|on|off|null|~|[0-9]+|0x[0-9a-f]+|0o[0-7]+|0b[01]+)$" . -}}
{{- . | quote -}}
{{- else -}}
{{- . -}}
{{- end -}}
{{- end -}}

{{- define "aap.serviceAccountName" -}}
{{- if .Values.serviceAccount.create -}}
{{- default (include "aap.fullname" .) .Values.serviceAccount.name -}}
{{- else -}}
{{- required "serviceAccount.name is required when serviceAccount.create is false" .Values.serviceAccount.name -}}
{{- end -}}
{{- end -}}

{{/* The Secret that holds the registry's token ("" when there is none: no token, no registry). */}}
{{- define "aap.registrySecretName" -}}
{{- if .Values.externalSecrets.enabled -}}
{{- printf "%s-registry" (include "aap.fullname" .) -}}
{{- else -}}
{{- .Values.registry.tokenSecret.name -}}
{{- end -}}
{{- end -}}

{{/* The key of that Secret. */}}
{{- define "aap.registrySecretKey" -}}
{{- if .Values.externalSecrets.enabled -}}token{{- else -}}{{- .Values.registry.tokenSecret.key -}}{{- end -}}
{{- end -}}

{{/* The activity source (AD-058 P2c): "true" or nothing. On when `activity.to` names peers; off by default and then nothing of it is rendered. */}}
{{- define "aap.activity" -}}
{{- $a := .Values.activity -}}
{{- if and (kindIs "map" $a) $a.to -}}true{{- end -}}
{{- end -}}

{{/* Route providers (AD-090): "true" or nothing. On while `routes.providers` names one; the operator then watches `AgentRoute`s. */}}
{{- define "aap.routes" -}}
{{- if and (kindIs "map" .Values.routes) (kindIs "map" .Values.routes.providers) .Values.routes.providers -}}true{{- end -}}
{{- end -}}

{{/* An `ingress` provider among them: "true" or nothing. It is what the operator's Role gets the right on Ingresses for. */}}
{{- define "aap.routesIngress" -}}
{{- if include "aap.routes" . -}}
{{- range $name, $p := .Values.routes.providers -}}
{{- if and (kindIs "map" $p) (eq (toString $p.kind) "ingress") -}}true{{- end -}}
{{- end -}}
{{- end -}}
{{- end -}}

{{/* The Secret the agents' pods read the activity bearer from (ANR-1030b): `activity.agentTokensSecret`, else the operator's own `tokenSecret`. */}}
{{- define "aap.activityAgentSecretName" -}}
{{- default .Values.activity.tokenSecret.name .Values.activity.agentTokensSecret.name -}}
{{- end -}}

{{- define "aap.activityAgentSecretKey" -}}
{{- default .Values.activity.tokenSecret.key .Values.activity.agentTokensSecret.key -}}
{{- end -}}

{{/* The activator (AD-087): "true" or nothing. On exactly while the activity source is on: the operator's file requires `activator.labels` then, because
an agent that sleeps needs something to wake it. */}}
{{- define "aap.activator" -}}
{{- include "aap.activity" . -}}
{{- end -}}

{{/* One name for every object of the activator in a namespace. The fullname is cut so that the suffix always fits in 63. */}}
{{- define "aap.activatorName" -}}
{{- printf "%s-activator" (include "aap.fullname" . | trunc 52 | trimSuffix "-") -}}
{{- end -}}

{{/* The labels of the activator's pods, the Deployment's selector, the Service's and the NetworkPolicy's, and the operator's file
`activator.labels`: ONE definition, so that they cannot differ. The `name` is not the operator's, so that the operator's own selector
(name and instance) never matches an activator pod. */}}
{{- define "aap.activatorSelectorLabels" -}}
app.kubernetes.io/name: {{ include "aap.activatorName" . | quote }}
app.kubernetes.io/instance: {{ .Release.Name | quote }}
app.kubernetes.io/component: activator
{{- end -}}

{{/* Who may call the agents through the activator, as JSON: `activity.activator.allowFrom`, else the API's `defaults.allowFrom`. */}}
{{- define "aap.activatorAllowFrom" -}}
{{- $own := .Values.activity.activator.allowFrom -}}
{{- if $own -}}
{{- toJson $own -}}
{{- else -}}
{{- $api := default (dict) .Values.api -}}
{{- $cfg := default (dict) (get $api "config") -}}
{{- $def := default (dict) (get $cfg "defaults") -}}
{{- toJson (default (list) (get $def "allowFrom")) -}}
{{- end -}}
{{- end -}}

{{/* The pod-minute meter (ANR-1103): "true" or nothing. Off by default, and then nothing of it is rendered. */}}
{{- define "aap.metering" -}}
{{- $m := .Values.metering -}}
{{- if and (kindIs "map" $m) (eq (toString $m.enabled) "true") -}}true{{- end -}}
{{- end -}}

{{/* The shared PostgreSQL cluster (AD-024, amended): "true" or nothing. Off by default, and then nothing of it is rendered or given a right. */}}
{{- define "aap.sharedPostgres" -}}
{{- $m := .Values.sharedPostgres -}}
{{- if and (kindIs "map" $m) (eq (toString $m.enabled) "true") -}}true{{- end -}}
{{- end -}}

{{/*
Run pods (values `runPods`, `runPodClasses`; slice D15a): "true" or nothing. Off by default, and then nothing of them is rendered,
checked or given a right.
*/}}
{{- define "aap.runPods" -}}
{{- /* A value that is no map is refused by aap.validate with its name: here it is "off", so that no template fails on it first. */ -}}
{{- $r := .Values.runPods -}}
{{- if and (kindIs "map" $r) (eq (toString $r.enabled) "true") -}}true{{- end -}}
{{- end -}}

{{/* The Role that lets an account make, find, watch and delete pods and exec in them, which the operator binds each agent's account to, and the name of the ConfigMap of the operator's settings is built on. */}}
{{- define "aap.runPodsRole" -}}
{{- printf "%s-run-pods" (include "aap.fullname" .) | trunc 63 | trimSuffix "-" -}}
{{- end -}}

{{/* The names of the admission policy and its binding, and of the PriorityClass: cluster-scoped, so they carry the namespace as well as the release. */}}
{{- define "aap.runPodsPolicy" -}}
{{- printf "%s-%s-run-pods" (include "aap.fullname" .) (include "aap.watchNamespace" .) | trunc 63 | trimSuffix "-" -}}
{{- end -}}

{{/* The priority class run pods have: the one named in values, else the chart's own <fullname>-<namespace>-run. */}}
{{- define "aap.runPodsPriorityClass" -}}
{{- default (printf "%s-%s-run" (include "aap.fullname" .) (include "aap.watchNamespace" .) | trunc 63 | trimSuffix "-") (default "" .Values.runPods.priorityClassName | toString | trim) -}}
{{- end -}}

{{/* Whether the chart renders that PriorityClass itself: no name in values. "true" or nothing. */}}
{{- define "aap.runPodsOwnPriorityClass" -}}
{{- if not (default "" .Values.runPods.priorityClassName | toString | trim) -}}true{{- end -}}
{{- end -}}

{{/* ADR 0052 (adam-rs): the image prefixes a repository's own devcontainer.json may name for a run pod's run container, trimmed, once each, in the order
   written, comma-joined (the coder chart's coder.runPodRepositoryImages). Empty: repository images are off and nothing of it renders. The operator's
   settings file carries the list and sets RUN_POD_REPOSITORY_IMAGES from it, and the admission policy below admits the run container alone under it. */}}
{{- define "aap.runPodRepositoryImages" -}}
{{- $prefixes := list -}}
{{- /* A value that is no map or no list is refused by aap.validate with its name: here it is "none", so that no template fails on it first. */ -}}
{{- $listed := list -}}
{{- if and (kindIs "map" .Values.runPods) (kindIs "map" .Values.runPods.repositoryImages) -}}
{{- $listed = default (list) .Values.runPods.repositoryImages.allowedPrefixes -}}
{{- end -}}
{{- if kindIs "slice" $listed -}}
{{- range $listed -}}
{{- $prefixes = append $prefixes (trim (toString .)) -}}
{{- end -}}
{{- end -}}
{{- join "," ($prefixes | uniq) -}}
{{- end -}}

{{/* The label the admission policy's binding selects the parameters of a service by (the operator puts it on the ConfigMap it makes). */}}
{{- define "aap.runPodsPolicyLabel" -}}agents.vymalo.com/run-pods-policy{{- end -}}
