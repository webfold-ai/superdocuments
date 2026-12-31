#!/usr/bin/env python3
"""Live native integration: iotaDB Hub publication -> pinned Superdocuments conversion."""
import hashlib
import json
import os
import pathlib
import socket
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request
from huggingface_hub import HfApi, CommitOperationAdd


def port():
    with socket.socket() as sock:
        sock.bind(("127.0.0.1",0));return sock.getsockname()[1]


def ready(url, child):
    for _ in range(200):
        if child.poll() is not None:raise RuntimeError("server exited")
        try:
            with urllib.request.urlopen(url,timeout=1):return
        except OSError:time.sleep(.05)
    raise RuntimeError("server readiness timeout")


with tempfile.TemporaryDirectory() as tmp:
    root=pathlib.Path(tmp)
    ports=[port() for _ in range(3)]
    hub=f"http://127.0.0.1:{ports[0]}"
    repo="demo/documents"
    native=pathlib.Path(sys.argv[1]).resolve()
    def mint(label, mode, repository):
        path=root/label
        subprocess.run([str(native.with_name("iotadb-mint-key")),str(root/"keys"),"test",label,str(path),mode,repository],
                       check=True,stdout=subprocess.DEVNULL)
        return path.read_text().strip()
    writer=mint("writer","--dataset-write",repo)
    reader=mint("reader","--dataset-read",repo)
    env=dict(os.environ,IOTADB_BIND="127.0.0.1",IOTADB_DATA_DIR=str(root/"data"),
             IOTADB_KLEIS_DIR=str(root/"keys"),IOTADB_AUTH_TENANT="test",IOTADB_ENABLE_S3="1",
             IOTADB_LAKE_DIR=str(root/"lake"))
    env.pop("IOTADB_ALLOW_UNAUTHENTICATED",None);env.pop("IOTADB_EPHEMERAL",None)
    server=subprocess.Popen([str(pathlib.Path(sys.argv[1]).resolve()),*map(str,ports)],env=env,
                            stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
    doc=None
    try:
        # Scope-limited keys cannot access general readiness routes.
        for _ in range(200):
            if server.poll() is not None:raise RuntimeError("server exited")
            try:
                with socket.create_connection(("127.0.0.1",ports[0]),timeout=1):break
            except OSError:time.sleep(.05)
        else:raise RuntimeError("server readiness timeout")
        api=HfApi(endpoint=hub,token=writer)
        api.create_repo(repo,repo_type="dataset",private=True)
        body=b"# Native Lorelake source\n\nVerified document contents.\n"
        commit=api.create_commit(repo,repo_type="dataset",commit_message="test",
            operations=[CommitOperationAdd(path_in_repo="doc.md",path_or_fileobj=body)]).oid
        settings=root/"settings.toml"
        settings.write_text("allow_private_addresses = true\n")
        address=f"127.0.0.1:{port()}"
        env=dict(os.environ,SUPERDOCUMENTS_DATASET_ORIGIN=hub,SUPERDOCUMENTS_DATASET_REPO=repo,
                 SUPERDOCUMENTS_DATASET_TOKEN=reader)
        doc=subprocess.Popen([str(pathlib.Path(sys.argv[2]).resolve()),"--settings",str(settings),
                              "--bind",address,"--allow-anonymous"],env=env,
                              stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
        base="http://"+address
        ready(base+"/capabilities",doc)
        def convert(revision,digest):
            request={"source":{"kind":"dataset","revision":revision,"path":"doc.md","sha256":digest},"options":{"output":"markdown"}}
            return urllib.request.urlopen(urllib.request.Request(base+"/v1/convert/source",
                data=json.dumps(request).encode(),headers={"Content-Type":"application/json"}))
        with convert(commit,hashlib.sha256(body).hexdigest()) as response:
            assert b"Verified document contents" in response.read()
        for revision,digest,expected in ((commit,"0"*64,502),("main",hashlib.sha256(body).hexdigest(),400)):
            try:
                convert(revision,digest)
                raise AssertionError("unpinned or corrupt source accepted")
            except urllib.error.HTTPError as exc:
                assert exc.code==expected
        print("PASS actual scoped native iotaDB -> Superdocuments conversion; wrong digest and mutable revision rejected")
    finally:
        if doc:doc.kill();doc.wait()
        server.kill();server.wait()
