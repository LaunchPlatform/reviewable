"""Invert rust-analyzer references independently of Reviewable's definition queries."""
import argparse
import collections
import json
import os
from pathlib import Path
import subprocess
import sys

import tree_sitter as ts
import tree_sitter_rust


def walk(node, caller=None):
    if node.type == "function_item":
        caller = node.child_by_field_name("name").start_byte
    yield node, caller
    for child in node.named_children:
        yield from walk(child, caller)


def pattern(node):
    parent = node.parent
    if parent.type == "field_expression" and parent.child_by_field_name("field") == node:
        node = parent
        kind = "method"
    elif parent.type == "scoped_identifier" and parent.child_by_field_name("name") == node:
        node = parent
        kind = "qualified"
    else:
        kind = "bare"
    if node.parent.type == "generic_function":
        node = node.parent
    if node.parent.type == "call_expression" and node.parent.child_by_field_name("function") == node:
        return kind
    if node.parent.type == "arguments" and kind != "method":
        return "callback"
    return "other"


def inventory(root):
    parser = ts.Parser(ts.Language(tree_sitter_rust.language()))
    names, functions = {}, []
    paths = [root / "build.rs"]
    for folder in ("src", "reviewable-ai", "reviewable-model"):
        paths.extend(sorted((root / folder).rglob("*.rs")))
    for path in paths:
        source = path.read_bytes()
        tree = parser.parse(source)
        if tree.root_node.has_error:
            print("parse errors", path.relative_to(root), file=sys.stderr)
        for node, caller in walk(tree.root_node):
            if node.type not in ("identifier", "field_identifier"):
                continue
            line, col = node.start_point
            prefix = source[node.start_byte-col:node.start_byte].decode()
            key = path.as_uri(), line, len(prefix.encode("utf-16-le")) // 2
            names[key] = dict(path=str(path.relative_to(root)), line=line+1, column=col,
                              byte=node.start_byte, name=node.text.decode(), caller=caller,
                              kind=pattern(node))
            if caller == node.start_byte:
                functions.append(key)
    print(len(paths), "files", len(names), "names", len(functions), "functions", file=sys.stderr)
    return names, functions


def send(server, **message):
    data = json.dumps(dict(jsonrpc="2.0", **message)).encode()
    server.stdin.write(f"Content-Length: {len(data)}\r\n\r\n".encode() + data)
    server.stdin.flush()


def receive(server):
    while True:
        header = server.stdout.readline()
        if not header:
            raise RuntimeError("analyzer stopped")
        if header.startswith(b"Content-Length:"):
            size = int(header.split(b":")[1])
        if header == b"\r\n":
            msg = json.loads(server.stdout.read(size))
            if "method" not in msg:
                return msg
            if "id" in msg:
                send(server, id=msg["id"], result=None)
            if msg["method"] == "experimental/serverStatus" and msg["params"]["quiescent"]:
                return msg


def references(server, root, functions):
    options = dict(numThreads=4, checkOnSave=False, diagnostics=dict(enable=False),
                   files=dict(watcher="client"), procMacro=dict(enable=False),
                   cargo=dict(features="all", buildScripts=dict(enable=False), extraArgs=["--offline"]))
    send(server, id=0, method="initialize", params=dict(
        rootUri=root.as_uri(), processId=os.getpid(), initializationOptions=options,
        capabilities=dict(experimental=dict(serverStatusNotification=True))))
    assert receive(server)["id"] == 0
    send(server, method="initialized", params={})
    while receive(server).get("method") != "experimental/serverStatus":
        pass
    queue = collections.deque((key, 0) for key in functions)
    pending = {}
    seq = 0
    while queue or pending:
        while queue and len(pending) < 8:
            seq += 1
            key, attempt = queue.popleft()
            pending[seq] = key, attempt
            uri, line, character = key
            send(server, id=seq, method="textDocument/references", params=dict(
                textDocument=dict(uri=uri), position=dict(line=line, character=character),
                context=dict(includeDeclaration=False)))
        msg = receive(server)
        if "id" not in msg:
            continue
        key, attempt = pending.pop(msg["id"])
        if "error" in msg:
            if attempt >= 3:
                raise RuntimeError(msg["error"]["code"])
            queue.append((key, attempt+1))
            continue
        for loc in msg["result"] or []:
            pos = loc["range"]["start"]
            yield (loc["uri"], pos["line"], pos["character"]), key


def is_use(row):
    # A trait default can report implementing declarations as references.
    return row["caller"] != row["byte"]


def main():
    args = argparse.ArgumentParser()
    args.add_argument("--trusted-root", required=True, type=Path)
    root = args.parse_args().trusted_root.resolve()
    names, functions = inventory(root)
    found = collections.defaultdict(set)
    with subprocess.Popen(["rust-analyzer"], cwd=root, stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE, env=dict(os.environ, CARGO_NET_OFFLINE="true")) as server:
        try:
            for use, target in references(server, root, functions):
                if use in names and names[use]["name"] == names[target]["name"]:
                    found[use].add(target)
        finally:
            server.kill()
    for use, targets in sorted(found.items()):
        if len(targets) == 1 and is_use(names[use]):
            target = names[next(iter(targets))]
            print(json.dumps(dict(**names[use], target=[target["path"], target["byte"]])))


if __name__ == "__main__":
    main()
