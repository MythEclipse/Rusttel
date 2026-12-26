use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query("ALTER TABLE dashboards DROP CONSTRAINT IF EXISTS dashboards_uid_key")
        .statement()
        .await?;
    tx.query("DROP INDEX IF EXISTS dashboards_uid_key")
        .statement()
        .await?;
    tx.schema()
        .alter("dashboards", |table| {
            table.unique(["project_id", "uid"]);
        })
        .await?;
    Ok(())
}
