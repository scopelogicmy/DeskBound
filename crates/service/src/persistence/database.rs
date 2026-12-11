use super::postgres_backend;
use rusqlite::types::{ToSqlOutput, ValueRef};
use std::{fmt, path::PathBuf, time::Duration};

const SQLITE_BUSY_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone)]
pub(crate) enum Backend {
    Sqlite { path: PathBuf },
    Postgres { url: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Dialect {
    Sqlite,
    Postgres,
}

pub(crate) struct Database {
    connection: Connection,
    in_transaction: bool,
}

enum Connection {
    Sqlite(rusqlite::Connection),
    Postgres(Box<postgres::Client>),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Value {
    Null,
    Integer(i64),
    Text(String),
    Bytes(Vec<u8>),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Row(pub(super) Vec<Value>);

#[derive(Debug)]
pub(crate) struct DatabaseFailure(String);

impl DatabaseFailure {
    pub(crate) fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl fmt::Display for DatabaseFailure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for DatabaseFailure {}

impl From<rusqlite::Error> for DatabaseFailure {
    fn from(error: rusqlite::Error) -> Self {
        Self(error.to_string())
    }
}

impl From<postgres::Error> for DatabaseFailure {
    fn from(error: postgres::Error) -> Self {
        Self(postgres_backend::describe_error(&error))
    }
}

impl From<DatabaseFailure> for String {
    fn from(failure: DatabaseFailure) -> Self {
        failure.0
    }
}

impl Database {
    pub(crate) fn open(backend: &Backend) -> Result<Self, DatabaseFailure> {
        let connection = match backend {
            Backend::Sqlite { path } => {
                let connection = rusqlite::Connection::open(path)?;
                connection.busy_timeout(SQLITE_BUSY_TIMEOUT)?;
                Connection::Sqlite(connection)
            }
            Backend::Postgres { url } => {
                Connection::Postgres(Box::new(postgres_backend::connect(url)?))
            }
        };
        Ok(Self {
            connection,
            in_transaction: false,
        })
    }

    pub(crate) fn dialect(&self) -> Dialect {
        match self.connection {
            Connection::Sqlite(_) => Dialect::Sqlite,
            Connection::Postgres(_) => Dialect::Postgres,
        }
    }

    pub(crate) fn json_text(&self, column: &str, path: &[&str]) -> String {
        match self.dialect() {
            Dialect::Sqlite => format!("json_extract({column},'$.{}')", path.join(".")),
            Dialect::Postgres => format!("({column}::jsonb #>> '{{{}}}')", path.join(",")),
        }
    }

    pub(crate) fn sqlite_connection(&self) -> Option<&rusqlite::Connection> {
        match &self.connection {
            Connection::Sqlite(connection) => Some(connection),
            Connection::Postgres(_) => None,
        }
    }

    pub(crate) fn execute(&mut self, sql: &str, values: &[Value]) -> Result<u64, DatabaseFailure> {
        match &mut self.connection {
            Connection::Sqlite(connection) => {
                let changed = connection.execute(sql, rusqlite::params_from_iter(values))?;
                Ok(changed as u64)
            }
            Connection::Postgres(client) => postgres_backend::execute(client, sql, values),
        }
    }

    pub(crate) fn execute_batch(&mut self, sql: &str) -> Result<(), DatabaseFailure> {
        match &mut self.connection {
            Connection::Sqlite(connection) => Ok(connection.execute_batch(sql)?),
            Connection::Postgres(client) => Ok(client.batch_execute(sql)?),
        }
    }

    pub(crate) fn query(
        &mut self,
        sql: &str,
        values: &[Value],
    ) -> Result<Vec<Row>, DatabaseFailure> {
        match &mut self.connection {
            Connection::Sqlite(connection) => {
                let mut statement = connection.prepare(sql)?;
                let width = statement.column_count();
                let rows = statement.query_map(rusqlite::params_from_iter(values), |row| {
                    (0..width)
                        .map(|index| row.get_ref(index).map(Value::from))
                        .collect::<Result<Vec<_>, _>>()
                        .map(Row)
                })?;
                Ok(rows.collect::<Result<Vec<_>, _>>()?)
            }
            Connection::Postgres(client) => postgres_backend::query(client, sql, values),
        }
    }

    pub(crate) fn query_optional(
        &mut self,
        sql: &str,
        values: &[Value],
    ) -> Result<Option<Row>, DatabaseFailure> {
        Ok(self.query(sql, values)?.into_iter().next())
    }

    pub(crate) fn query_one(
        &mut self,
        sql: &str,
        values: &[Value],
    ) -> Result<Row, DatabaseFailure> {
        self.query_optional(sql, values)?
            .ok_or_else(|| DatabaseFailure::new("Query returned no rows"))
    }

    pub(crate) fn query_row<T>(
        &mut self,
        sql: &str,
        values: &[Value],
        read: impl FnOnce(&Row) -> Result<T, DatabaseFailure>,
    ) -> Result<T, DatabaseFailure> {
        read(&self.query_one(sql, values)?)
    }

    pub(crate) fn query_row_optional<T>(
        &mut self,
        sql: &str,
        values: &[Value],
        read: impl FnOnce(&Row) -> Result<T, DatabaseFailure>,
    ) -> Result<Option<T>, DatabaseFailure> {
        self.query_optional(sql, values)?
            .map(|row| read(&row))
            .transpose()
    }

    pub(crate) fn query_map<T>(
        &mut self,
        sql: &str,
        values: &[Value],
        read: impl FnMut(&Row) -> Result<T, DatabaseFailure>,
    ) -> Result<Vec<T>, DatabaseFailure> {
        self.query(sql, values)?.iter().map(read).collect()
    }

    pub(crate) fn transaction<T, E: From<DatabaseFailure>>(
        &mut self,
        work: impl FnOnce(&mut Database) -> Result<T, E>,
    ) -> Result<T, E> {
        if self.in_transaction {
            return Err(DatabaseFailure::new("Nested transactions are not supported").into());
        }
        match self.connection {
            Connection::Sqlite(_) => self.execute_batch("BEGIN IMMEDIATE")?,
            Connection::Postgres(_) => {
                self.execute_batch(postgres_backend::BEGIN_SERIALIZED_WRITE)?
            }
        }
        self.in_transaction = true;
        let outcome = work(self);
        self.in_transaction = false;
        match outcome {
            Ok(value) => {
                self.execute_batch("COMMIT")?;
                Ok(value)
            }
            Err(error) => {
                self.execute_batch("ROLLBACK")?;
                Err(error)
            }
        }
    }
}

pub(crate) trait ColumnValue: Sized {
    fn from_column(value: &Value) -> Option<Self>;
}

impl ColumnValue for String {
    fn from_column(value: &Value) -> Option<Self> {
        match value {
            Value::Text(text) => Some(text.clone()),
            _ => None,
        }
    }
}

impl ColumnValue for i64 {
    fn from_column(value: &Value) -> Option<Self> {
        match value {
            Value::Integer(number) => Some(*number),
            _ => None,
        }
    }
}

impl ColumnValue for u64 {
    fn from_column(value: &Value) -> Option<Self> {
        i64::from_column(value).and_then(|number| u64::try_from(number).ok())
    }
}

impl ColumnValue for u32 {
    fn from_column(value: &Value) -> Option<Self> {
        i64::from_column(value).and_then(|number| u32::try_from(number).ok())
    }
}

impl ColumnValue for i32 {
    fn from_column(value: &Value) -> Option<Self> {
        i64::from_column(value).and_then(|number| i32::try_from(number).ok())
    }
}

impl ColumnValue for usize {
    fn from_column(value: &Value) -> Option<Self> {
        i64::from_column(value).and_then(|number| usize::try_from(number).ok())
    }
}

impl ColumnValue for bool {
    fn from_column(value: &Value) -> Option<Self> {
        i64::from_column(value).map(|number| number != 0)
    }
}

impl<T: ColumnValue> ColumnValue for Option<T> {
    fn from_column(value: &Value) -> Option<Self> {
        match value {
            Value::Null => Some(None),
            other => T::from_column(other).map(Some),
        }
    }
}

pub(crate) trait IntoValue {
    fn to_value(&self) -> Result<Value, DatabaseFailure>;
}

impl<T: IntoValue + ?Sized> IntoValue for &T {
    fn to_value(&self) -> Result<Value, DatabaseFailure> {
        (**self).to_value()
    }
}

impl IntoValue for str {
    fn to_value(&self) -> Result<Value, DatabaseFailure> {
        Ok(Value::Text(self.to_owned()))
    }
}

impl IntoValue for String {
    fn to_value(&self) -> Result<Value, DatabaseFailure> {
        Ok(Value::Text(self.clone()))
    }
}

impl IntoValue for bool {
    fn to_value(&self) -> Result<Value, DatabaseFailure> {
        Ok(Value::Integer(i64::from(*self)))
    }
}

impl IntoValue for i64 {
    fn to_value(&self) -> Result<Value, DatabaseFailure> {
        Ok(Value::Integer(*self))
    }
}

impl IntoValue for i32 {
    fn to_value(&self) -> Result<Value, DatabaseFailure> {
        Ok(Value::Integer(i64::from(*self)))
    }
}

impl IntoValue for u32 {
    fn to_value(&self) -> Result<Value, DatabaseFailure> {
        Ok(Value::Integer(i64::from(*self)))
    }
}

impl IntoValue for u64 {
    fn to_value(&self) -> Result<Value, DatabaseFailure> {
        Value::try_from(*self)
    }
}

impl IntoValue for usize {
    fn to_value(&self) -> Result<Value, DatabaseFailure> {
        i64::try_from(*self)
            .map(Value::Integer)
            .map_err(|_| DatabaseFailure::new("Value exceeds the signed 64-bit range"))
    }
}

impl<T: IntoValue> IntoValue for Option<T> {
    fn to_value(&self) -> Result<Value, DatabaseFailure> {
        self.as_ref().map_or(Ok(Value::Null), IntoValue::to_value)
    }
}

macro_rules! values {
    ($($value:expr),* $(,)?) => {
        [$($crate::persistence::database::IntoValue::to_value(&$value)?),*]
    };
}
pub(crate) use values;

impl Row {
    pub(crate) fn get<T: ColumnValue>(&self, index: usize) -> Result<T, DatabaseFailure> {
        T::from_column(self.value(index)?).ok_or_else(|| {
            DatabaseFailure::new(format!(
                "Column {index} is not a {}",
                std::any::type_name::<T>()
            ))
        })
    }

    fn value(&self, index: usize) -> Result<&Value, DatabaseFailure> {
        self.0
            .get(index)
            .ok_or_else(|| DatabaseFailure::new(format!("Column {index} is out of range")))
    }

    fn mismatch(&self, index: usize, expected: &str) -> DatabaseFailure {
        DatabaseFailure::new(format!("Column {index} is not {expected}"))
    }

    pub(crate) fn text(&self, index: usize) -> Result<String, DatabaseFailure> {
        self.optional_text(index)?
            .ok_or_else(|| self.mismatch(index, "text"))
    }

    pub(crate) fn optional_text(&self, index: usize) -> Result<Option<String>, DatabaseFailure> {
        match self.value(index)? {
            Value::Text(text) => Ok(Some(text.clone())),
            Value::Null => Ok(None),
            _ => Err(self.mismatch(index, "text")),
        }
    }

    pub(crate) fn integer(&self, index: usize) -> Result<i64, DatabaseFailure> {
        self.optional_integer(index)?
            .ok_or_else(|| self.mismatch(index, "an integer"))
    }

    pub(crate) fn optional_integer(&self, index: usize) -> Result<Option<i64>, DatabaseFailure> {
        match self.value(index)? {
            Value::Integer(value) => Ok(Some(*value)),
            Value::Null => Ok(None),
            _ => Err(self.mismatch(index, "an integer")),
        }
    }

    pub(crate) fn unsigned(&self, index: usize) -> Result<u64, DatabaseFailure> {
        u64::try_from(self.integer(index)?).map_err(|_| self.mismatch(index, "unsigned"))
    }

    pub(crate) fn bytes(&self, index: usize) -> Result<Vec<u8>, DatabaseFailure> {
        match self.value(index)? {
            Value::Bytes(bytes) => Ok(bytes.clone()),
            Value::Text(text) => Ok(text.as_bytes().to_vec()),
            _ => Err(self.mismatch(index, "bytes")),
        }
    }
}

impl From<ValueRef<'_>> for Value {
    fn from(value: ValueRef<'_>) -> Self {
        match value {
            ValueRef::Null => Self::Null,
            ValueRef::Integer(value) => Self::Integer(value),
            ValueRef::Real(value) => Self::Text(value.to_string()),
            ValueRef::Text(text) => Self::Text(String::from_utf8_lossy(text).into_owned()),
            ValueRef::Blob(bytes) => Self::Bytes(bytes.to_vec()),
        }
    }
}

impl rusqlite::ToSql for Value {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(match self {
            Self::Null => ToSqlOutput::Borrowed(ValueRef::Null),
            Self::Integer(value) => ToSqlOutput::Borrowed(ValueRef::Integer(*value)),
            Self::Text(text) => ToSqlOutput::Borrowed(ValueRef::Text(text.as_bytes())),
            Self::Bytes(bytes) => ToSqlOutput::Borrowed(ValueRef::Blob(bytes)),
        })
    }
}

impl From<&str> for Value {
    fn from(text: &str) -> Self {
        Self::Text(text.into())
    }
}

impl From<String> for Value {
    fn from(text: String) -> Self {
        Self::Text(text)
    }
}

impl From<&String> for Value {
    fn from(text: &String) -> Self {
        Self::Text(text.clone())
    }
}

impl From<bool> for Value {
    fn from(value: bool) -> Self {
        Self::Integer(i64::from(value))
    }
}

impl From<i64> for Value {
    fn from(value: i64) -> Self {
        Self::Integer(value)
    }
}

impl From<u8> for Value {
    fn from(value: u8) -> Self {
        Self::Integer(value.into())
    }
}

impl From<i32> for Value {
    fn from(value: i32) -> Self {
        Self::Integer(value.into())
    }
}

impl From<u32> for Value {
    fn from(value: u32) -> Self {
        Self::Integer(value.into())
    }
}

impl TryFrom<u64> for Value {
    type Error = DatabaseFailure;
    fn try_from(value: u64) -> Result<Self, Self::Error> {
        i64::try_from(value)
            .map(Self::Integer)
            .map_err(|_| DatabaseFailure::new(format!("{value} exceeds the signed integer range")))
    }
}

impl From<&[u8]> for Value {
    fn from(bytes: &[u8]) -> Self {
        Self::Bytes(bytes.to_vec())
    }
}

impl From<Vec<u8>> for Value {
    fn from(bytes: Vec<u8>) -> Self {
        Self::Bytes(bytes)
    }
}

impl<T: Into<Value>> From<Option<T>> for Value {
    fn from(value: Option<T>) -> Self {
        value.map_or(Self::Null, Into::into)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn memory() -> Result<Database, DatabaseFailure> {
        let mut database = Database::open(&Backend::Sqlite {
            path: PathBuf::from(":memory:"),
        })?;
        database.execute_batch("CREATE TABLE sample(id INTEGER PRIMARY KEY, value)")?;
        Ok(database)
    }

    #[test]
    fn sqlite_round_trips_every_value_kind() -> Result<(), DatabaseFailure> {
        let mut database = memory()?;
        let values = [
            Value::Null,
            Value::Integer(-5),
            Value::Integer(i64::MAX),
            Value::Text("é中🙂".into()),
            Value::Bytes(vec![0, 255]),
        ];
        for (id, value) in values.iter().enumerate() {
            database.execute(
                "INSERT INTO sample(id,value) VALUES(?1,?2)",
                &[Value::try_from(id as u64)?, value.clone()],
            )?;
        }
        let rows = database.query("SELECT value FROM sample ORDER BY id", &[])?;
        let read: Vec<Value> = rows.into_iter().map(|row| row.0[0].clone()).collect();
        assert_eq!(read, values);
        Ok(())
    }

    #[test]
    fn row_accessors_convert_and_reject_mismatches() -> Result<(), DatabaseFailure> {
        let mut database = memory()?;
        let row = database.query_one("SELECT -1, 'text', NULL, x'00ff'", &[])?;
        assert_eq!(row.integer(0)?, -1);
        assert!(row.unsigned(0).is_err());
        assert_eq!(row.text(1)?, "text");
        assert!(row.integer(1).is_err());
        assert_eq!(row.optional_text(2)?, None);
        assert_eq!(row.optional_integer(2)?, None);
        assert_eq!(row.bytes(3)?, vec![0, 255]);
        assert!(row.text(9).is_err());
        Ok(())
    }

    #[test]
    fn transaction_rolls_back_on_error() -> Result<(), DatabaseFailure> {
        let mut database = memory()?;
        let outcome: Result<(), DatabaseFailure> = database.transaction(|database| {
            database.execute("INSERT INTO sample(id,value) VALUES(1,'kept?')", &[])?;
            Err(DatabaseFailure::new("work failed"))
        });
        assert!(outcome.is_err());
        let count = database
            .query_one("SELECT count(*) FROM sample", &[])?
            .unsigned(0)?;
        assert_eq!(count, 0);
        database.transaction(|database| {
            database.execute("INSERT INTO sample(id,value) VALUES(2,'kept')", &[])
        })?;
        let count = database
            .query_one("SELECT count(*) FROM sample", &[])?
            .unsigned(0)?;
        assert_eq!(count, 1);
        Ok(())
    }

    #[test]
    fn nested_transaction_is_refused() -> Result<(), DatabaseFailure> {
        let mut database = memory()?;
        let outcome: Result<(), DatabaseFailure> =
            database.transaction(|database| database.transaction(|_| Ok(())));
        assert!(outcome.is_err());
        database.transaction(|_| Ok::<_, DatabaseFailure>(()))?;
        Ok(())
    }

    #[test]
    fn unsigned_values_beyond_signed_range_are_refused() {
        assert!(Value::try_from(u64::MAX).is_err());
    }
}

#[cfg(test)]
pub(crate) mod postgres_testing {
    use super::*;

    pub(crate) fn test_database_url() -> Option<String> {
        let url = std::env::var("DESKBOUND_TEST_DATABASE_URL").ok();
        if url.is_none() {
            eprintln!("skipped: DESKBOUND_TEST_DATABASE_URL is not set");
        }
        url
    }

    pub(crate) struct TemporaryDatabase {
        admin_url: String,
        name: String,
        pub(crate) url: String,
    }

    impl TemporaryDatabase {
        pub(crate) fn create(admin_url: &str) -> Result<Self, DatabaseFailure> {
            let name = format!("deskbound_test_{}", uuid::Uuid::new_v4().simple());
            let mut admin = Database::open(&Backend::Postgres {
                url: admin_url.into(),
            })?;
            admin.execute_batch(&format!("CREATE DATABASE {name}"))?;
            let (base, _) = admin_url
                .rsplit_once('/')
                .ok_or_else(|| DatabaseFailure::new("Test database URL has no database name"))?;
            Ok(Self {
                admin_url: admin_url.into(),
                url: format!("{base}/{name}"),
                name,
            })
        }

        pub(crate) fn backend(&self) -> Backend {
            Backend::Postgres {
                url: self.url.clone(),
            }
        }
    }

    impl Drop for TemporaryDatabase {
        fn drop(&mut self) {
            if let Ok(mut admin) = Database::open(&Backend::Postgres {
                url: self.admin_url.clone(),
            }) {
                let _ = admin.execute_batch(&format!(
                    "DROP DATABASE IF EXISTS {} WITH (FORCE)",
                    self.name
                ));
            }
        }
    }
}

#[cfg(test)]
mod postgres_tests {
    use super::postgres_testing::{TemporaryDatabase, test_database_url};
    use super::*;

    fn sample(temporary: &TemporaryDatabase) -> Result<Database, DatabaseFailure> {
        let mut database = Database::open(&temporary.backend())?;
        database.execute_batch(
            "CREATE TABLE sample(id BIGINT PRIMARY KEY, number BIGINT, word TEXT, data BYTEA)",
        )?;
        Ok(database)
    }

    #[test]
    fn postgres_round_trips_every_value_kind() -> Result<(), DatabaseFailure> {
        let Some(url) = test_database_url() else {
            return Ok(());
        };
        let temporary = TemporaryDatabase::create(&url)?;
        let mut database = sample(&temporary)?;
        database.execute(
            "INSERT INTO sample(id,number,word,data) VALUES(?1,?2,?3,?4)",
            &[
                Value::Integer(1),
                Value::Integer(i64::MAX),
                Value::Text("é中🙂".into()),
                Value::Bytes(vec![0, 255]),
            ],
        )?;
        database.execute(
            "INSERT INTO sample(id,number,word,data) VALUES(?1,?2,?3,?4)",
            &[Value::Integer(2), Value::Null, Value::Null, Value::Null],
        )?;
        let rows = database.query("SELECT number,word,data FROM sample ORDER BY id", &[])?;
        assert_eq!(rows[0].integer(0)?, i64::MAX);
        assert_eq!(rows[0].text(1)?, "é中🙂");
        assert_eq!(rows[0].bytes(2)?, vec![0, 255]);
        assert_eq!(rows[1].0, vec![Value::Null, Value::Null, Value::Null]);
        let row = database.query_one(
            "SELECT (SELECT count(*) FROM sample), EXISTS(SELECT 1 FROM sample WHERE id=?1), -5",
            &[Value::Integer(2)],
        )?;
        assert_eq!(row.unsigned(0)?, 2);
        assert_eq!(row.integer(1)?, 1);
        assert_eq!(row.integer(2)?, -5);
        Ok(())
    }

    #[test]
    fn postgres_placeholders_ignore_string_literals() -> Result<(), DatabaseFailure> {
        let Some(url) = test_database_url() else {
            return Ok(());
        };
        let temporary = TemporaryDatabase::create(&url)?;
        let mut database = Database::open(&temporary.backend())?;
        let row = database.query_one("SELECT '?1', 'it''s ?2', ?1", &["x".into()])?;
        assert_eq!(row.text(0)?, "?1");
        assert_eq!(row.text(1)?, "it's ?2");
        assert_eq!(row.text(2)?, "x");
        Ok(())
    }

    #[test]
    fn postgres_transaction_rolls_back_on_error() -> Result<(), DatabaseFailure> {
        let Some(url) = test_database_url() else {
            return Ok(());
        };
        let temporary = TemporaryDatabase::create(&url)?;
        let mut database = sample(&temporary)?;
        let outcome: Result<(), DatabaseFailure> = database.transaction(|database| {
            database.execute("INSERT INTO sample(id) VALUES(1)", &[])?;
            Err(DatabaseFailure::new("work failed"))
        });
        assert!(outcome.is_err());
        database
            .transaction(|database| database.execute("INSERT INTO sample(id) VALUES(2)", &[]))?;
        let count = database
            .query_one("SELECT count(*) FROM sample", &[])?
            .unsigned(0)?;
        assert_eq!(count, 1);
        Ok(())
    }

    #[test]
    fn postgres_concurrent_sequence_allocation_has_no_duplicates() -> Result<(), DatabaseFailure> {
        let Some(url) = test_database_url() else {
            return Ok(());
        };
        let temporary = TemporaryDatabase::create(&url)?;
        let mut database = Database::open(&temporary.backend())?;
        database.execute_batch("CREATE TABLE allocation(n BIGINT NOT NULL)")?;
        let workers: Vec<_> = (0..8)
            .map(|_| {
                let backend = temporary.backend();
                std::thread::spawn(move || -> Result<(), DatabaseFailure> {
                    let mut database = Database::open(&backend)?;
                    for _ in 0..25 {
                        database.transaction(|database| {
                            let next = database
                                .query_one("SELECT COALESCE(MAX(n),0)+1 FROM allocation", &[])?
                                .integer(0)?;
                            database.execute("INSERT INTO allocation(n) VALUES(?1)", &[next.into()])
                        })?;
                    }
                    Ok(())
                })
            })
            .collect();
        for worker in workers {
            worker
                .join()
                .map_err(|_| DatabaseFailure::new("allocation worker panicked"))??;
        }
        let row = database.query_one("SELECT count(*), count(DISTINCT n) FROM allocation", &[])?;
        assert_eq!((row.unsigned(0)?, row.unsigned(1)?), (200, 200));
        Ok(())
    }

    #[test]
    fn connection_failure_hides_password() {
        let outcome = Database::open(&Backend::Postgres {
            url: "postgres://deskbound:secret-xyz@127.0.0.1:1/deskbound".into(),
        });
        let Err(failure) = outcome else {
            panic!("connection to a closed port succeeded");
        };
        let message = failure.to_string();
        assert!(!message.contains("secret-xyz"), "{message}");
        assert!(message.contains("127.0.0.1:1"), "{message}");
    }

    #[test]
    fn server_rejection_names_the_server_reason() {
        let Some(admin_url) = test_database_url() else {
            return;
        };
        let base = admin_url
            .rsplit_once('/')
            .map_or(admin_url.as_str(), |(base, _)| base);
        let outcome = Database::open(&Backend::Postgres {
            url: format!("{base}/deskbound_database_that_does_not_exist"),
        });
        let Err(failure) = outcome else {
            panic!("connection to a missing database succeeded");
        };
        let message = failure.to_string();
        assert!(message.contains("3D000"), "{message}");
        assert!(!message.contains("deskbound@"), "{message}");
    }
}
