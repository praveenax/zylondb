import shutil
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from zylondb import ZylonDB, ZylonError


class TestZylonDBPython(unittest.TestCase):
    def setUp(self) -> None:
        self.db_dir = tempfile.mkdtemp(prefix="zylondb-py-")

    def tearDown(self) -> None:
        shutil.rmtree(self.db_dir, ignore_errors=True)

    def test_crud_indexes_queries_ttl_and_errors(self) -> None:
        with ZylonDB.open(self.db_dir, sync_policy="always") as db:
            users = db.collection("users")
            users.create_index("idx_email", ["email"], kind="hash", unique=True)
            users.create_index("idx_age", ["age"], kind="btree")

            alice = users.insert(
                {
                    "name": "Alice",
                    "age": 28,
                    "city": "Chennai",
                    "email": "alice@example.com",
                }
            )
            self.assertEqual(len(alice["_id"]), 26)

            users.insert(
                {
                    "name": "Bob",
                    "age": 16,
                    "city": "Mumbai",
                    "email": "bob@example.com",
                }
            )
            users.insert(
                {
                    "name": "Charlie",
                    "age": 35,
                    "city": "Chennai",
                    "email": "charlie@example.com",
                }
            )

            with self.assertRaises(ZylonError) as ctx:
                users.insert(
                    {
                        "name": "Dup",
                        "age": 40,
                        "city": "Delhi",
                        "email": "alice@example.com",
                    }
                )
            self.assertEqual(ctx.exception.code, "UNIQUE_VIOLATION")

            adults = (
                users.where("age")
                .gte(18)
                .sort("age", "desc")
                .limit(10)
                .get()
            )
            self.assertEqual([u["name"] for u in adults], ["Charlie", "Alice"])

            # Concurrent open fails with LOCKED
            with self.assertRaises(ZylonError) as lock_ctx:
                ZylonDB.open(self.db_dir)
            self.assertEqual(lock_ctx.exception.code, "LOCKED")

            # TTL insert & check
            temp = users.insert_with_ttl(
                {"name": "Temp", "age": 21, "email": "temp@example.com"},
                60_000,
            )
            remaining = users.ttl(temp["_id"])
            self.assertIsNotNone(remaining)
            self.assertGreater(remaining, 0)
            self.assertTrue(users.delete(temp["_id"]))

            stats = db.stats()
            self.assertEqual(stats["liveKeys"], 3)
            self.assertEqual(db.collections(), ["users"])

        # Reopen after context manager exit confirms persistence
        with ZylonDB.open(self.db_dir) as reopened:
            self.assertEqual(reopened.collection("users").count(), 3)


if __name__ == "__main__":
    unittest.main()
