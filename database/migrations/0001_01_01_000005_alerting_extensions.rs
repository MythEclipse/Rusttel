use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("alert_rules", |table| {
            table.big_integer("keep_firing_for_seconds").default(0);
            table.string("kind").default("alert");
            table.string("record").nullable();
            table.string("group_name").default("default");
        })
        .await?;

    Ok(())
}
