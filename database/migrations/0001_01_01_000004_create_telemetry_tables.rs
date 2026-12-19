use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("projects", |table| {
            table.id();
            table.string("name");
            table.string("slug").unique();
            table.text("description").nullable();
            table.timestamps();
        })
        .await?;

    tx.schema()
        .create("api_tokens", |table| {
            table.id();
            table.foreign_id("project_id").index();
            table.string("name");
            table.string("token_hash").unique();
            table.string("token_prefix");
            table.timestamp("last_used_at").nullable();
            table.timestamps();
        })
        .await?;

    tx.schema()
        .create("dashboards", |table| {
            table.id();
            table.foreign_id("project_id").index();
            table.string("uid").unique();
            table.string("title");
            table.json("panels");
            table.timestamps();
        })
        .await?;

    tx.schema()
        .create("alert_rules", |table| {
            table.id();
            table.foreign_id("project_id").index();
            table.string("name");
            table.text("query");
            table.big_integer("for_seconds").default(0);
            table.json("labels");
            table.json("annotations");
            table.boolean("enabled").default(true);
            table.timestamps();
        })
        .await?;

    tx.schema()
        .create("retention_policies", |table| {
            table.id();
            table.foreign_id("project_id").index();
            table.string("signal");
            table.big_integer("hot_retention_seconds").default(604800);
            table.big_integer("cold_retention_seconds").default(7776000);
            table.string("upload_policy").default("on_close");
            table.timestamps();
        })
        .await?;

    tx.schema()
        .create("telemetry_blocks", |table| {
            table.id();
            table.string("tenant").index();
            table.string("signal");
            table.string("block_ulid");
            table.big_integer("min_time").default(0);
            table.big_integer("max_time").default(0);
            table.big_integer("series_count").default(0);
            table.big_integer("sample_count").default(0);
            table.big_integer("size_bytes").default(0);
            table.string("checksum").default("");
            table.string("location").default("local");
            table.string("s3_key").default("");
            table.string("state").default("local");
            table.timestamps();
        })
        .await?;

    tx.schema()
        .create("silences", |table| {
            table.id();
            table.foreign_id("project_id").index();
            table.json("matchers");
            table.big_integer("starts_at").default(0);
            table.big_integer("ends_at").default(0);
            table.string("created_by").default("");
            table.text("comment").default("");
            table.timestamps();
        })
        .await
}
