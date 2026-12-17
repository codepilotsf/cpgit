"""Disposable policy, comparison and actual ref transaction tests."""
from concurrent.futures import ThreadPoolExecutor
import sqlite3
import tempfile
from pathlib import Path
from integration import Service, run


def exercise(root):
    s = Service(root)
    try:
        user, _, _ = s.identity("contributor")
        admin, _, _ = s.identity("maintainer")
        reader, _, _ = s.identity("observer")
        other, _, _ = s.identity("other")
        repo = s.provision("example", default_branch="trunk", object_format="sha256")
        grants = [(user, "writer"), (reader, "reader"), (admin, "admin")]
        s.acl(repo, grants)
        path = root/"data"/"repos"/repo[:2]/(repo+".git")
        work = root/"work"
        run(["git", "init", "--object-format=sha256", "-b", "trunk", work])

        def git(*args):
            return run(["git", *args], cwd=work).stdout.strip()

        def push(ref):
            # This fixture seeds the bare repository directly. integration.py
            # exercises the real SSH hooks and separate client fetch.
            git("--git-dir",path,"fetch","--update-head-ok",work,"+HEAD:refs/heads/"+ref)
            return git("rev-parse", "HEAD")

        def commit(text):
            (work/"file").write_text(text)
            git("add", ".")
            git("commit", "-m", text)

        git("config", "user.email", "example@example.invalid")
        git("config", "user.name", "Test")
        def inventory(who):
            page = s.request("GET", "/v1/repositories?acting_user_id="+who)
            assert page["activity_error"] is False
            return {item["id"]:item.get("activity") for item in page["items"]}

        assert inventory(reader)[repo] == {"last_commit":None, "open_prs":0, "last_pr_at":None}
        assert inventory(other)[repo] is None
        assert all("activity" not in item for item in s.request("GET","/v1/repositories")["items"])
        s.api("GET","/v1/repositories?acting_user_id=invalid",expected=422)
        # Promotion keeps a person's explicit review role. Global admin access
        # never supplies a missing grant, or upgrades a reviewer from reader.
        bridge = s.request("POST", "/v1/tokens", {"user_id":s.operator,"scopes":["bridge"]})["token"]
        s.api("GET", "/v1/repositories?acting_user_id="+s.operator,token=bridge,expected=403)
        for who in (admin, other, reader):
            s.request("PATCH", "/v1/users/"+who, {"service_admin":True}, version=1)
        assert inventory(other)[repo] is None
        assert inventory(admin)[repo] is not None
        prefix = f"/v1/repositories/{repo}/pulls/"
        s.api("POST",prefix+"list",dict(acting_user_id=admin, state="open"),token=bridge,expected=200)
        s.api("POST",prefix+"list",dict(acting_user_id=other, state="open"),token=bridge,expected=404)
        s.api("POST",prefix+"create",dict(acting_user_id=reader,source="topic",target="trunk",title="Test",body=""),
              token=bridge,key="reader-role",expected=403)
        for who in (other, reader):
            s.request("PATCH","/v1/users/"+who,{"service_admin":False},version=2)
        commit("base")
        old = push("trunk")

        # Imported commits can contain legacy bytes without an encoding header.
        legacy = root/"legacy"
        legacy.write_bytes(b"tree " + git("rev-parse", "HEAD^{tree}").encode() +
                           b"\nauthor Ren\xe9 <a@example.invalid> 1700000000 +0000\n"
                           b"committer Test <b@example.invalid> 1700000000 +0000\n\nCaf\xe9\n")
        tip = git("--git-dir", path, "hash-object", "-t", "commit", "-w", legacy)
        git("--git-dir", path, "update-ref", "refs/heads/trunk", tip, old)
        summary = inventory(reader)[repo]
        assert summary["open_prs"] == 0
        assert summary["last_commit"] == dict(author="Ren\ufffd", subject="Caf\ufffd", timestamp=1700000000)
        git("--git-dir", path, "update-ref", "refs/heads/trunk", old, tip)

        source = "t3/add-skills"
        push(source)
        prefix = f"/v1/repositories/{repo}/pulls/"

        def call(op, who=user, status=200, version=None, key=None, **data):
            return s.api("POST", prefix+op, {"acting_user_id":who, **data},
                         expected=status, version=version, key=key)[1]

        create = dict(source=source, target="trunk", title="Add skills", body="## Tests\nPassed")
        call("create", status=409, key="empty", head=old, target_oid=old, **create)
        git("commit","--allow-empty","-m","same tree")
        push(source)
        assert call("compare",source=source)["status"]=="empty"
        call("compare", source=source, target=source, status=422)
        call("compare", source="../bad", status=422)
        call("list", other, 404, state="open")
        token = s.request("POST", "/v1/tokens", {
            "user_id": other, "scopes": ["manage"], "repositories": [repo]
        })["token"]
        s.api("POST", prefix+"list", dict(acting_user_id=admin, state="open"), token=token, expected=403)
        s.api("GET","/v1/repositories?acting_user_id="+admin,token=token,expected=403)
        s.api("GET","/v1/repositories?acting_user_id=invalid",token=token,expected=403)
        second = s.provision("separate")
        assert inventory(reader)[second] is None
        s.api("POST", f"/v1/repositories/{second}/pulls/list",
              dict(acting_user_id=admin, state="open"), expected=404)
        s.request("PATCH", "/v1/users/"+reader, dict(enabled=False), version=3)
        call("list", reader, 404, state="open")
        assert inventory(reader)[repo] is None
        s.request("PATCH", "/v1/users/"+reader, dict(enabled=True), version=4)
        block = s.request("POST", "/v1/emergency-denies",
                          dict(target_type="repository", target_id=repo, reason="fixture"))["id"]
        call("list", admin, 404, state="open")
        assert repo not in inventory(admin)
        s.request("POST", f"/v1/emergency-denies/{block}/clear")
        call("list", reader, state="open")
        call("create", reader, 403, key="denied", **create)
        (work/'odd\t"\n').write_bytes(b"\0binary")
        commit("<script>unsafe</script>")
        head = push(source)
        comp = call("compare", source=source)
        assert comp["head"] == head and comp["target"] == "trunk" and comp["base"] == old, comp
        assert "Binary files" in comp["changes"]["patch"] and "\\t" in comp["changes"]["patch"]
        create.update(head=head, target_oid=old)
        with ThreadPoolExecutor(2) as pool:
            results = list(pool.map(lambda key:call("create",key=key,**create),["one","two"]))
        assert {r["number"] for r in results} == {1}
        assert sum(r["existing"] for r in results) == 1
        assert call("create",key="one",**create)==results[0]
        call("create",key="one",status=409,**{**create,"title":"changed"})
        assert len(call("list",state="open")["items"])==1
        activity=inventory(reader)[repo]
        assert activity["last_commit"]==dict(subject="base", author="Test",
                                             timestamp=int(git("show","-s","--format=%ct",old)))
        assert activity["open_prs"]==1 and activity["last_pr_at"]>0
        rev = dict(number=1,head=head,target_oid=old)
        call("approve",status=403,key="no",version=1,**rev)
        call("merge",status=403,key="no",version=1,**rev)
        call("comment",reader,403,1,"no",number=1,body="no")
        call("request_changes",admin,200,1,"review",**rev)
        call("comment",admin,200,2,"reason",number=1,body="Change this")
        call("merge",admin,409,3,"blocked",**rev)
        call("close",status=412,key="close",version=1,number=1)
        call("close",key="close",version=3,number=1)
        call("reopen",key="reopen",version=4,**rev)
        call("edit",key="edit",version=5,number=1,title="Updated",body="Tests")
        git("reset","--hard",old)
        commit("fixed")
        new = push(source)
        call("merge",admin,412,6,"stale",**rev)
        assert git("ls-remote",path,"refs/heads/trunk").startswith(old)
        detail=call("view",reader,number=1)
        assert detail["review"]=="unreviewed" and detail["events"]["items"][0]["stale"]
        assert detail["comparison"]["head"]==new
        rev.update(head=new)
        call("approve",admin,200,6,"approve",**rev)
        s.acl(repo,grants[:2])
        call("merge",admin,404,7,"revoked",**rev)
        assert inventory(admin)[repo] is None
        s.acl(repo,grants)
        deny=s.request("POST","/v1/emergency-denies",{"target_type":"user","target_id":admin,"reason":"test"})["id"]
        call("merge",admin,404,7,"emergency",**rev)
        s.request("POST",f"/v1/emergency-denies/{deny}/clear")
        s.transition(repo,"archive")
        call("merge",admin,403,7,"archive",**rev)
        s.transition(repo,"unarchive")
        git("reset","--hard",old)
        commit("different")
        push("trunk")
        assert call("view",admin,number=1)["blocked"]=="diverged"
        call("merge",admin,412,7,"moved",**rev)
        git("reset","--hard",old)
        push("trunk")
        git("--git-dir",path,"update-ref","-d","refs/heads/"+source)
        assert call("view",admin,number=1)["blocked"]=="missing"
        git("reset","--hard",new)
        push(source)
        push("trunk")
        assert call("view",admin,number=1)["blocked"]=="integrated"
        git("reset","--hard",old)
        push("trunk")
        def merge(key):
            return s.api("POST",prefix+"merge",dict(acting_user_id=admin,**rev),version=7,key=key)
        with ThreadPoolExecutor(2) as pool:
            merges=list(pool.map(merge,["merge1","merge2"]))
        assert sorted(status for status,_ in merges)[0]==200 and sum(status==200 for status,_ in merges)==1,merges
        winner=next(i for i,r in enumerate(merges) if r[0]==200)
        assert merges[winner][1]["result"]==new
        assert git("ls-remote",path,"refs/heads/trunk").startswith(new)
        assert call("view",admin,number=1)["state"]=="merged"
        assert inventory(reader)[repo]["last_commit"]["subject"]=="fixed"
        assert inventory(reader)[repo]["open_prs"]==0
        commit("later")
        later=push("trunk")
        assert merge("merge"+str(winner+1))==merges[winner]
        assert git("ls-remote",path,"refs/heads/trunk").startswith(later)
        assert call("create",key="one",**create)==results[0]
        db=sqlite3.connect(root/"data/control/service.sqlite3")
        assert db.execute("SELECT result FROM audit_events WHERE action='pull.merge' ORDER BY id").fetchall()==[("intent",),("completed",)]
        # Crash boundary with real refs. Force the final audit transaction to
        # abort after update-ref, then restart and verify exactly one completion.
        commit("next change")
        next_head=push("next")
        case=dict(source="next",target="trunk",title="Another change",body="",head=next_head,target_oid=later)
        created=call("create",admin,key="solo",**case)
        assert created["number"]==2
        with db:
            db.execute("""CREATE TRIGGER interrupt_completion BEFORE INSERT ON audit_events
              WHEN NEW.action='pull.merge' AND NEW.result='completed'
              BEGIN SELECT RAISE(ABORT,'fixture'); END""")
        confirmation=dict(number=2,head=next_head,target_oid=later)
        call("merge",admin,503,1,"solo-merge",**confirmation)
        assert git("ls-remote",path,"refs/heads/trunk").startswith(next_head)
        assert db.execute("SELECT count(*) FROM pull_receipts WHERE response IS NULL").fetchone()==(1,)
        # Pending status must not distinguish an inaccessible repository.
        s.api("PATCH", "/v1/repositories/"+repo, {"name":"blocked"}, token=token, version=1, expected=404)
        s.api("PATCH", "/v1/repositories/"+repo, {"name":"blocked"}, version=1, expected=409)
        s.stop(kill=True)
        with db:
            db.execute("DROP TRIGGER interrupt_completion")
        s.start()
        assert call("merge",admin,200,1,"solo-merge",**confirmation)["result"]==next_head
        assert call("view",admin,number=2)["state"]=="merged"
        # Oversized output must not turn into a clean diff.
        (work/"large").write_text("a"*200000)
        commit("large")
        push("large")
        assert call("compare",source="large")["changes"]=={"unavailable":True}
        git("reset","--hard",later)
        push("trunk")
        s.stop()
        # Seed the precise durable intent state for a crash after Git but
        # before SQL completion. A different observed target must not be reset.
        with db:
            db.execute("UPDATE pull_requests SET state='open',result=NULL,merged_at=NULL,merged_by=NULL WHERE number=1")
            db.execute("UPDATE pull_receipts SET response=NULL WHERE key=?",("merge"+str(winner+1),))
        s.start()
        assert merge("merge"+str(winner+1))[0]==409
        assert git("ls-remote",path,"refs/heads/trunk").startswith(later)
        assert db.execute("SELECT result FROM audit_events WHERE action='pull.merge' ORDER BY id DESC LIMIT 1").fetchone()==("unknown",)
        s.stop()
        git("reset","--hard",new)
        push("trunk")
        with db:
            db.execute("UPDATE pull_receipts SET response=NULL WHERE key=?",("merge"+str(winner+1),))
        s.start()
        assert call("view",number=1)["result"]==new
        metadata=s.request("GET","/v1/repositories/"+repo)
        result=s.request("POST",f"/v1/repositories/{repo}/purge",{"confirm_name":"example"},version=metadata["version"],key="purge")
        call("view",admin,404,number=1)
        s.wait(result["operation_id"])
        for table in ("pull_requests","pull_events","pull_receipts"):
            assert db.execute("SELECT count(*) FROM "+table).fetchone()==(0,)
        print("PASS: SHA-256 review, concurrent create/merge, policy, stale comparisons, recovery, purge")
    finally:
        s.stop()


def races(root):
    s = Service(root)
    try:
        admin, _, _ = s.identity("Admin")
        repo = s.provision("example")
        s.acl(repo, [(admin, "admin")])
        path = root/"data"/"repos"/repo[:2]/(repo+".git")
        def git(*args):
            return run(["git", "--git-dir", path, *args]).stdout.strip()

        work=root/"work"
        run(["git","init","-b","main",work])
        commits=[]
        for entry in ("base","topic","other"):
            (work/"file").write_text(entry)
            run(["git","add","file"],cwd=work)
            run(["git","-c","user.name=Test","-c","user.email=test@example.invalid","commit","-m",entry],cwd=work)
            commits.append(run(["git","rev-parse","HEAD"],cwd=work).stdout.strip())
        old,head,other=commits
        git("fetch",work,"HEAD:refs/heads/other")
        s.stop()
        wrapper=root/"test-git"
        wrapper.write_text(f"""#!/usr/bin/python3
import os,subprocess,sys
if 'update-ref' in sys.argv:
    branch=open({str(root/'race')!r}).read()
    subprocess.run(['/usr/bin/git','--git-dir',{str(path)!r},'update-ref','refs/heads/'+branch,{other!r}], check=True)
os.execv('/usr/bin/git',['git',*sys.argv[1:]])
""")
        wrapper.chmod(0o700)
        with s.cfg.open("a") as f:
            f.write(f'git="{wrapper}"\n')
        s.start()
        prefix=f"/v1/repositories/{repo}/pulls/"
        tips=dict(acting_user_id=admin,head=head,target_oid=old)
        for i,branch in enumerate(["topic","main"]):
            git("update-ref","refs/heads/main",old)
            git("update-ref","refs/heads/topic",head)
            if not i:
                s.request("POST",prefix+"create",dict(source="topic",target="main",title="Race",body="",**tips),key="create")
            (root/"race").write_text(branch)
            s.api("POST",prefix+"merge",dict(number=1,**tips),version=i+1,key=branch,expected=409)
            assert git("rev-parse","main")==(old if branch=="topic" else other)
            assert git("rev-parse","topic")==(other if branch=="topic" else head)
            assert s.request("POST",prefix+"view",dict(acting_user_id=admin,number=1))["state"]=="open"
        print("PASS: source and target moves at update-ref preserve the competing ref and keep the PR open")
    finally:
        s.stop()


if __name__=="__main__":
    with tempfile.TemporaryDirectory() as directory:
        exercise(Path(directory))
    with tempfile.TemporaryDirectory() as directory:
        races(Path(directory))
