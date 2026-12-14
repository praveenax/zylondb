import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
// In an external project after `npm install zylondb`, use:
// import { ZylonDB, ZylonError } from "zylondb";
import { ZylonDB, ZylonError } from "../../packages/zylondb/dist/index.js";

const dbDir = mkdtempSync(join(tmpdir(), "zylondb-node-app-"));

async function main() {
  const db = await ZylonDB.open(dbDir, {
    syncPolicy: "always",
    autoCompactThreshold: 4,
  });

  try {
    const projects = db.collection("projects");
    const issues = db.collection("issues");
    const sessions = db.collection("sessions");

    // 1. Create secondary indexes (unique hash + B-Tree range)
    await projects.createIndex({
      name: "idx_project_slug",
      fields: ["slug"],
      kind: "hash",
      unique: true,
    });
    await issues.createIndex({
      name: "idx_issue_priority",
      fields: ["priority"],
      kind: "btree",
    });

    // 2. Insert a project and initial issues
    const project = await projects.insert({
      slug: "zylon-core",
      name: "ZylonDB Core",
      openIssues: 2,
    });

    const [issueA, issueB] = await issues.insertMany([
      {
        projectId: project._id,
        title: "Add Windows ARM64 CI target",
        status: "open",
        priority: 2,
        tags: ["ci", "windows"],
        votes: 3,
      },
      {
        projectId: project._id,
        title: "Document WAL compaction thresholds",
        status: "open",
        priority: 1,
        tags: ["docs"],
        votes: 7,
      },
    ]);

    // 3. Enforce unique constraint
    try {
      await projects.insert({ slug: "zylon-core", name: "Duplicate" });
    } catch (err) {
      if (err instanceof ZylonError && err.code === "UNIQUE_VIOLATION") {
        console.log("Unique index enforced:", err.message);
      } else {
        throw err;
      }
    }

    // 4. Atomic partial patch with optimistic concurrency (_version CAS)
    const patched = await issues.patch(
      issueA._id,
      {
        $set: { status: "in_progress" },
        $inc: { votes: 1 },
        $push: { tags: "release" },
      },
      { expectedVersion: 1 }
    );
    console.log("Patched issue:", patched?.title, "votes:", patched?.votes, "_version:", patched?._version);

    // 5. Multi-collection atomic transaction: close issueB and decrement openIssues
    await db.commitTx([
      {
        op: "patch",
        collection: "issues",
        id: issueB._id,
        patch: { $set: { status: "closed" } },
        expectedVersion: 1,
      },
      {
        op: "patch",
        collection: "projects",
        id: project._id,
        patch: { $inc: { openIssues: -1 } },
        expectedVersion: 1,
      },
    ]);

    // 6. Query open/in-progress issues sorted by priority
    const activeIssues = await issues
      .where("status")
      .ne("closed")
      .sort("priority", "desc")
      .limit(10)
      .get();
    console.log("Active issues:", activeIssues.map((i) => `${i.title} (p${i.priority})`));

    // 7. Ephemeral session token with TTL (expires automatically after 60s)
    const session = await sessions.insertWithTtl(
      { userId: "alice", role: "maintainer" },
      60_000
    );
    const remainingMs = await sessions.ttl(session._id);
    console.log("Session TTL remaining (ms):", remainingMs);

    // 8. Storage stats & compaction
    const stats = await db.stats();
    console.log("Storage stats:", stats);
  } finally {
    await db.close();
    rmSync(dbDir, { recursive: true, force: true });
  }
}

main().catch((err) => {
  console.error(err);
  process.exitCode = 1;
});
