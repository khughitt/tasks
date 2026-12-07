"""Exercise the installed Hostkit retention source with an interrupted mixed batch."""

import argparse
import json
from pathlib import Path
import shutil
import sys
from unittest import mock


def verify(hostkit):
    sys.path[:0] = [str(hostkit / "src"), str(hostkit / "tests")]
    from fixtures.git_index_retention import CleanupFixture, retention

    case = CleanupFixture()
    case.setUp()
    try:
        def assert_repository(repo):
            case.assertEqual(Path(case.f.read(repo, "rev-parse", "--show-toplevel").strip()), repo)
            case.assertEqual(Path(case.f.read(repo, "rev-parse", "--absolute-git-dir").strip()), repo / ".git")

        ordinary = case.f.root / "ordinary"
        shutil.copytree(case.repo, ordinary)
        assert_repository(ordinary)
        case.record("records-old")
        saved, _ = case.record("records-latest", age=35)
        original_index = case.f.read(case.repo, "ls-files", "--stage", index=saved / "index")
        case.assertTrue(original_index)
        with mock.patch.object(case, "repo", ordinary):
            case.record("ordinary-old")
            case.record("ordinary-latest", age=35)
        peer_records = case.replicas()
        peer_ordinary = peer_records.parent / ordinary.name
        shutil.copytree(ordinary, peer_ordinary)
        assert_repository(peer_ordinary)

        case.ctx["_fault"] = "after-remove-copies"
        status, output = case.coordinated(prune=True)
        case.assertEqual(status, 1, output)
        journals = case.journals()
        case.assertEqual(len(journals), 1)
        case.assertEqual({group["repository"] for group in journals[0]["groups"]}, {"repo", "ordinary"})
        case.assertEqual(journals[0]["state"], "partial")
        case.assertTrue(case.ref_exists(stamp="records-old"))
        case.assertTrue(case.ref_exists(ordinary, stamp="ordinary-old"))

        case.ctx.pop("_fault")
        status, output = case.coordinated(prune=True)
        case.assertEqual(status, 0, output)
        case.assertFalse(case.ref_exists(stamp="records-old"))
        case.assertFalse(case.ref_exists(ordinary, stamp="ordinary-old"))
        # Propagate the confirmed fixture ref removals before changing either scope.
        for repo, stamp in [(peer_records, "records-old"), (peer_ordinary, "ordinary-old")]:
            case.f.git(repo, "update-ref", "-d", retention.REF_PREFIX + stamp)
        status, output = case.coordinated(prune=True)
        case.assertEqual(status, 0, output)
        complete = case.journals()
        case.assertEqual([journal["state"] for journal in complete], ["complete"])

        archive = case.f.base / "archive-records"
        case.repo.rename(archive)
        peer_records.rename(case.f.base / "peer-archive-records")
        decisions = case.decisions()
        case.assertFalse(decisions["errors"])
        case.assertTrue(any(item["reason"] == "scope-excluded" and item["repository"] == "repo"
                            for item in decisions["kept"]))
        case.assertTrue(case.ref_exists(archive, stamp="records-latest"))
        case.assertEqual((saved / "index").read_bytes(), case.raw)
        recovered_index = case.f.base / "recovered-index"
        shutil.copyfile(saved / "index", recovered_index)
        recovered = case.f.read(archive, "ls-files", "--stage", index=recovered_index)
        case.assertEqual(recovered, original_index)
        case.assertTrue(case.ref_exists(ordinary, stamp="ordinary-latest"))
        status, output = case.coordinated(prune=False)
        case.assertEqual(status, 0, output)
        return {"mixed_journal": "settled before exclusion", "peer_inventories": 2,
                "legacy_index_verified": True, "ordinary_scope_retained": True,
                "interrupted": journals[0], "settled": complete[0]}
    finally:
        case.doCleanups()


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("hostkit", type=lambda value: Path(value).resolve())
    print(json.dumps(verify(parser.parse_args().hostkit)))
