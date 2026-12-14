#!/usr/bin/env python3
"""Project what the adam-rs chart `deploy/coder` renders onto the shape the parity test reads.

Reads the rendered manifests (multi-document YAML) on stdin and writes one JSON document on stdout:
for every StatefulSet and Deployment its pods (the agent container, the native sidecars, volumes,
mounts, probes, resources, security context, the service account), the claims the chart makes, the
ConfigMap `<svc>-mcp` with its JSON parsed, the PodDisruptionBudgets and what the Service selects.

With `runPods.enabled` (D15a) it also projects what the chart renders for run pods under `runPods`: the
pod template (`<svc>-run-pod`, parsed), the ResourceQuota, the PriorityClass, the NetworkPolicy of the run
pods, the ServiceAccount, the Role and its binding, and the admission policy with its binding. A render
without run pods has no `runPods` key.

Since adam-rs #135 (the egress proxy, ADR 0042, slice D15c) it also projects, under `runPods.egressProxy`, the
six objects of the proxy: its Deployment, Service, ServiceAccount, allow-list ConfigMap, PodDisruptionBudget and
NetworkPolicy. They are found by the label `app.kubernetes.io/component: egress-proxy`, which no other object of
the chart carries; their ServiceAccount, Service, ConfigMap, NetworkPolicy, PodDisruptionBudget and Deployment would
otherwise be taken for the coder's own.

Since adam-rs #137 (the git sandbox, slice D15d) the coder's pod with run pods has the `git-sandbox` native sidecar, three
volumes of kinds the projection did not know (`emptyDir` twice and the `projected` volume `kube-api-access`, the account's
credentials, mounted in the coder container alone), `automountServiceAccountToken: false` and `GIT_SANDBOX_SOCKET`. The
volumes are projected whole (the sources of the projected one as the chart writes them), and a container's
`readOnlyRootFilesystem` is projected when it is on; any other deviation from the chart's `containerSecurityContext` raises.

Only facts the operator promises to keep are projected. The chart's own conveniences (labels,
ExternalSecret, the CloudNativePG cluster, pull secrets, scheduling hints) are left out: the golden's
README lists them. Needs PyYAML (`pip install pyyaml`).
"""
import json
import os
import sys

import yaml

# Variables of the coder pod the projection leaves out. `ALLOW_COMMANDS_NEXT_TO_SECRETS` is the chart's
# acknowledgement (`runPods.allowCommandsNextToSecrets`, adam-rs #131) that a command may read the GitHub
# App key file; the operator takes it from `extraEnv` (the goldens' README says so).
NOT_PROJECTED_ENV = {"ALLOW_COMMANDS_NEXT_TO_SECRETS"}


def source(entry):
    """The source of an env entry, as the three kinds the operator has."""
    name = entry["name"]
    if "value" in entry:
        return {"name": name, "literal": str(entry["value"])}
    ref = entry.get("valueFrom", {})
    if "secretKeyRef" in ref:
        r = ref["secretKeyRef"]
        return {"name": name, "secret": {"name": r["name"], "key": r["key"]}}
    if "fieldRef" in ref:
        return {"name": name, "field": ref["fieldRef"]["fieldPath"]}
    raise SystemExit(f"env {name}: a value source this projection does not know: {entry}")


def probe(p):
    if p is None:
        return None
    out = {"period": p.get("periodSeconds"), "timeout": p.get("timeoutSeconds"),
           "failureThreshold": p.get("failureThreshold")}
    if "httpGet" in p:
        out["http"] = p["httpGet"]["path"]
    elif "exec" in p:
        out["exec"] = p["exec"]["command"]
    else:
        raise SystemExit(f"a probe this projection does not know: {p}")
    return out


# What `containerSecurityContext` of the chart says, and so what the operator does to every container (`aap-runtime-kubernetes`).
STANDARD_CONTAINER_SECURITY = {"allowPrivilegeEscalation": False, "capabilities": {"drop": ["ALL"]}}


def read_only_root(c):
    """Whether the container's root file system is read-only (the git sandbox's is). Raises for any other deviation from the
    standard container security, so that a hardening the operator does not make is not skipped silently. The pod-wide seccomp
    profile (`RuntimeDefault`) is the operator's too, so a container that says it again says nothing new."""
    sc = dict(c.get("securityContext") or {})
    read_only = bool(sc.pop("readOnlyRootFilesystem", False))
    seccomp = sc.pop("seccompProfile", None)
    if seccomp not in (None, {"type": "RuntimeDefault"}):
        raise SystemExit(f"container {c['name']}: a seccomp profile this projection does not know: {seccomp}")
    if sc != STANDARD_CONTAINER_SECURITY:
        raise SystemExit(f"container {c['name']}: a security context this projection does not know: {sc}")
    return read_only


def container(c):
    res = c.get("resources", {})
    out = container_facts(c, res)
    # Only when on, so that the containers that never set it are projected as they always were.
    if read_only_root(c):
        out["readOnlyRootFilesystem"] = True
    return out


def container_facts(c, res):
    return {
        "image": c["image"],
        "command": c.get("command", []),
        "args": c.get("args", []),
        "env": [source(e) for e in c.get("env", []) if e["name"] not in NOT_PROJECTED_ENV],
        "mounts": [{"name": m["name"], "path": m["mountPath"], "readOnly": bool(m.get("readOnly", False))}
                   for m in c.get("volumeMounts", [])],
        "probes": {k: probe(c.get(k + "Probe")) for k in ("startup", "liveness", "readiness")},
        "resources": {"requests": res.get("requests", {}), "limits": res.get("limits", {})},
        "port": (c.get("ports") or [{}])[0].get("containerPort"),
    }


def volume(v):
    out = {"name": v["name"]}
    if "persistentVolumeClaim" in v:
        out.update(kind="persistentVolumeClaim", claim=v["persistentVolumeClaim"]["claimName"])
    elif "secret" in v:
        s = v["secret"]
        out.update(kind="secret", secret=s["secretName"], mode=s.get("defaultMode"),
                   items=[{"key": i["key"], "path": i["path"]} for i in s.get("items", [])])
    elif "configMap" in v:
        c = v["configMap"]
        out.update(kind="configMap", configMap=c["name"], mode=c.get("defaultMode"))
    elif "emptyDir" in v:
        e = v["emptyDir"] or {}
        out.update(kind="emptyDir", medium=e.get("medium"), sizeLimit=e.get("sizeLimit"))
    elif "projected" in v:
        # The account's credentials (`kube-api-access`): the sources are the chart's own, whole.
        p = v["projected"]
        out.update(kind="projected", mode=p.get("defaultMode"), sources=p["sources"])
    else:
        raise SystemExit(f"a volume this projection does not know: {v}")
    return out


def workload(doc):
    pod = doc["spec"]["template"]["spec"]
    sc = pod.get("securityContext", {})
    containers = pod["containers"]
    if len(containers) != 1:
        raise SystemExit("expected one agent container")
    return {
        "kind": doc["kind"],
        "replicas": doc["spec"]["replicas"],
        "serviceAccount": pod.get("serviceAccountName"),
        "automountServiceAccountToken": bool(pod.get("automountServiceAccountToken", False)),
        "terminationGracePeriodSeconds": pod.get("terminationGracePeriodSeconds"),
        "securityContext": {k: sc.get(k) for k in ("runAsUser", "runAsGroup", "fsGroup", "fsGroupChangePolicy")},
        "agent": container(containers[0]),
        "sidecars": {c["name"]: container(c) for c in pod.get("initContainers", [])
                     if c.get("restartPolicy") == "Always"},
        "volumes": [volume(v) for v in pod.get("volumes", [])],
        "claimTemplates": [
            {"name": t["metadata"]["name"], "accessModes": t["spec"]["accessModes"],
             "storage": t["spec"]["resources"]["requests"]["storage"],
             "storageClass": t["spec"].get("storageClassName")}
            for t in doc["spec"].get("volumeClaimTemplates", [])],
    }


def run_pod_object(doc, run_pods):
    """Project one object the chart renders for run pods, or return False when it is not one."""
    kind, name = doc["kind"], doc["metadata"]["name"]
    if kind == "ConfigMap" and name.endswith("-run-pod"):
        run_pods["template"] = {"name": name, "pod": yaml.safe_load(doc["data"]["pod.yaml"])}
    elif kind == "ResourceQuota":
        run_pods["quota"] = {"name": name, "hard": doc["spec"]["hard"], "scopeSelector": doc["spec"]["scopeSelector"]}
    elif kind == "PriorityClass":
        run_pods["priorityClass"] = {"name": name, "value": doc["value"],
                                     "preemptionPolicy": doc.get("preemptionPolicy"),
                                     "globalDefault": doc.get("globalDefault")}
    elif kind == "NetworkPolicy" and name.endswith("-run-pods"):
        s = doc["spec"]
        run_pods["networkPolicy"] = {"name": name, "podSelector": s["podSelector"], "policyTypes": s["policyTypes"],
                                     "ingress": s.get("ingress", []), "egress": s.get("egress", [])}
    elif kind == "ServiceAccount":
        run_pods["serviceAccount"] = {"name": name, "automountServiceAccountToken": doc.get("automountServiceAccountToken")}
    elif kind == "Role":
        run_pods["role"] = {"name": name, "rules": doc["rules"]}
    elif kind == "RoleBinding":
        run_pods["roleBinding"] = {"name": name, "roleRef": doc["roleRef"], "subjects": doc["subjects"]}
    elif kind == "ValidatingAdmissionPolicy":
        s = doc["spec"]
        run_pods["admissionPolicy"] = {
            "name": name, "failurePolicy": s["failurePolicy"], "matchConstraints": s["matchConstraints"],
            "matchConditions": s["matchConditions"], "variables": s["variables"],
            "validations": [{"expression": v["expression"], "message": v["message"]} for v in s["validations"]]}
    elif kind == "ValidatingAdmissionPolicyBinding":
        s = doc["spec"]
        run_pods["admissionBinding"] = {"name": name, "policyName": s["policyName"],
                                        "validationActions": s["validationActions"],
                                        "matchResources": s["matchResources"]}
    else:
        return False
    return True


# The labels that select the proxy's pods; the chart's other labels (version, managed-by, chart) are the release's.
EGRESS_COMPONENT = "egress-proxy"
EGRESS_LABELS = ("app.kubernetes.io/name", "app.kubernetes.io/instance", "app.kubernetes.io/component")


def egress_labels(doc):
    labels = doc["metadata"].get("labels", {})
    return {k: labels[k] for k in EGRESS_LABELS if k in labels}


def egress_container(c):
    """The proxy's container, whole: every field the operator reproduces."""
    return {
        "name": c["name"],
        "image": c["image"],
        "imagePullPolicy": c.get("imagePullPolicy"),
        "command": c.get("command", []),
        "args": c.get("args", []),
        "env": [source(e) for e in c.get("env", [])],
        "ports": c.get("ports", []),
        "securityContext": c.get("securityContext"),
        "lifecycle": c.get("lifecycle"),
        "readinessProbe": c.get("readinessProbe"),
        "livenessProbe": c.get("livenessProbe"),
        "resources": c.get("resources", {}),
        "volumeMounts": c.get("volumeMounts", []),
    }


def egress_object(doc, egress):
    """Project one object of the egress proxy (adam-rs ADR 0042)."""
    kind, name = doc["kind"], doc["metadata"]["name"]
    labels = egress_labels(doc)
    if kind == "Deployment":
        spec = doc["spec"]
        pod = spec["template"]["spec"]
        egress["deployment"] = {
            "name": name, "labels": labels, "replicas": spec["replicas"], "strategy": spec["strategy"],
            "selector": spec["selector"],
            "podLabels": spec["template"]["metadata"]["labels"],
            # The checksum itself is the chart's (a hash of its rendered ConfigMap): only that there is one is compared.
            "podAnnotationKeys": sorted(spec["template"]["metadata"].get("annotations", {})),
            "serviceAccountName": pod.get("serviceAccountName"),
            "automountServiceAccountToken": pod.get("automountServiceAccountToken"),
            "enableServiceLinks": pod.get("enableServiceLinks"),
            "terminationGracePeriodSeconds": pod.get("terminationGracePeriodSeconds"),
            "securityContext": pod.get("securityContext"),
            "containers": [egress_container(c) for c in pod["containers"]],
            "volumes": pod.get("volumes", []),
        }
    elif kind == "Service":
        egress["service"] = {"name": name, "labels": labels, "type": doc["spec"]["type"],
                             "selector": doc["spec"]["selector"], "ports": doc["spec"]["ports"]}
    elif kind == "ServiceAccount":
        egress["serviceAccount"] = {"name": name, "labels": labels,
                                    "automountServiceAccountToken": doc.get("automountServiceAccountToken")}
    elif kind == "ConfigMap":
        egress["allowList"] = {"name": name, "labels": labels, "data": doc["data"]}
    elif kind == "PodDisruptionBudget":
        egress["podDisruptionBudget"] = {"name": name, "labels": labels, "minAvailable": doc["spec"]["minAvailable"],
                                         "selector": doc["spec"]["selector"]}
    elif kind == "NetworkPolicy":
        s = doc["spec"]
        egress["networkPolicy"] = {"name": name, "labels": labels, "podSelector": s["podSelector"],
                                   "policyTypes": s["policyTypes"], "ingress": s.get("ingress", []),
                                   "egress": s.get("egress", [])}
    else:
        raise SystemExit(f"an object of the egress proxy this projection does not know: {kind} {name}")


def schema_env_map():
    """`path -> variable` from the `x-adam-env` of adam-rs's `docs/reference/adam-coder.config.schema.json`.

    Since adam-rs ADR 0099 the chart renders a deployment's settings into `adam.yaml`, not into the pod's
    environment, and adam reads the environment over the file. The operator renders the environment, so the projection
    turns each setting of the file back into the variable that carries it (the schema says which). A reference
    (`${VAR}`) is skipped: the variable is already in the pod's environment, from a Secret."""
    path = os.environ.get("ADAM_CONFIG_SCHEMA")
    if not path:
        raise SystemExit("set ADAM_CONFIG_SCHEMA to adam-rs's docs/reference/adam-coder.config.schema.json")
    mapping = {}

    def walk(node, trail):
        if not isinstance(node, dict):
            return
        if "x-adam-env" in node:
            mapping[".".join(trail)] = node["x-adam-env"]
        for key, child in node.items():
            walk(child, trail if key == "properties" else trail + [key])

    walk(json.load(open(path)).get("properties", {}), [])
    return mapping


def flatten(node, mapping, trail=()):
    """The settings of the file as `(path, value)`: a mapped path is a setting whole, even when its value is an object."""
    if isinstance(node, dict) and ".".join(trail) not in mapping:
        for k, v in node.items():
            yield from flatten(v, mapping, trail + (k,))
    else:
        yield ".".join(trail), node


def env_text(value):
    if isinstance(value, bool):
        return "true" if value else "false"
    if isinstance(value, list):
        return ",".join(env_text(v) for v in value)
    if isinstance(value, dict):
        return json.dumps(value, sort_keys=True, separators=(",", ":"))
    return str(value)


def settings_env(adam_yaml, mapping):
    """The literal variables a deployment's `adam.yaml` stands for, in the file's order."""
    out = []
    for path, value in flatten(yaml.safe_load(adam_yaml) or {}, mapping):
        name = mapping.get(path)
        if name in NOT_PROJECTED_ENV:
            continue
        if name is None:
            raise SystemExit(f"adam.yaml: a setting `{path}` the schema does not map to a variable")
        if value is None:
            continue  # a null setting is unset: no variable, never the text "None"
        text = env_text(value)
        if "${" in text:
            continue
        out.append({"name": name, "literal": text})
    return out


def fold_settings(workloads, settings, mapping):
    """Append the settings of each workload's `adam.yaml` to its agent's environment (a variable it already has wins)."""
    for w in workloads.values():
        for v in w["volumes"]:
            if v["name"] == "config" and v["kind"] == "configMap" and v["configMap"] in settings:
                have = {e["name"] for e in w["agent"]["env"]}
                w["agent"]["env"] += [e for e in settings_env(settings[v["configMap"]], mapping) if e["name"] not in have]
                # The file is the chart's way to carry the settings; the operator carries them as variables, so the
                # volume and its mount are not part of what the operator promises.
                w["volumes"] = [x for x in w["volumes"] if x["name"] != "config"]
                w["agent"]["mounts"] = [m for m in w["agent"]["mounts"] if m["name"] != "config"]


def main():
    mapping = schema_env_map()
    settings = {}
    out = {"workloads": {}, "claims": {}, "configMaps": {}, "podDisruptionBudgets": {}, "service": None}
    run_pods = {}
    egress = {}
    for doc in yaml.safe_load_all(sys.stdin):
        if not doc:
            continue
        kind, name = doc["kind"], doc["metadata"]["name"]
        if doc["metadata"].get("labels", {}).get("app.kubernetes.io/component") == EGRESS_COMPONENT:
            egress_object(doc, egress)
        elif kind in ("StatefulSet", "Deployment"):
            out["workloads"][name] = workload(doc)
        elif kind == "PersistentVolumeClaim":
            s = doc["spec"]
            out["claims"][name] = {"accessModes": s["accessModes"], "storage": s["resources"]["requests"]["storage"],
                                   "storageClass": s.get("storageClassName")}
        elif run_pod_object(doc, run_pods):
            pass
        elif kind == "ConfigMap":
            if "adam.yaml" in doc["data"]:
                settings[name] = doc["data"]["adam.yaml"]
            else:
                out["configMaps"][name] = {k: json.loads(v) for k, v in doc["data"].items()}
        elif kind == "PodDisruptionBudget":
            out["podDisruptionBudgets"][name] = {"minAvailable": doc["spec"]["minAvailable"]}
        elif kind == "Service":
            out["service"] = {"name": name, "port": doc["spec"]["ports"][0]["port"],
                              "selects": doc["spec"]["selector"]["app.kubernetes.io/name"]}
    fold_settings(out["workloads"], settings, mapping)
    if egress and not run_pods:
        raise SystemExit("an egress proxy without run pods")
    if run_pods:
        # The budget is rendered for more than one replica only.
        needed = {"deployment", "service", "serviceAccount", "allowList", "networkPolicy"}
        if egress.get("deployment", {}).get("replicas", 0) > 1:
            needed.add("podDisruptionBudget")
        missing = needed - set(egress)
        if missing:
            raise SystemExit(f"run pods without these objects of the egress proxy: {sorted(missing)}")
        run_pods["egressProxy"] = egress
        out["runPods"] = run_pods
    json.dump(out, sys.stdout, indent=2, sort_keys=True)
    sys.stdout.write("\n")


main()
