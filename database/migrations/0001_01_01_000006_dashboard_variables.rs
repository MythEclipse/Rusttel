use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("dashboards", |table| {
            table.json("variables").nullable();
            table.string("folder").default("General");
            table.big_integer("version").default(1);
            table.json("tags").nullable();
        })
        .await
}
