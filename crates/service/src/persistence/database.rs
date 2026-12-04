use rusqlite::types::{ToSqlOutput, ValueRef};
use std::{fmt, path::PathBuf, time::Duration};

const SQLITE_BUSY_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone)]
pub(crate) enum Backend {
    Sqlite { path: PathBuf },
}

pub(crate) enum Database {
    Sqlite {
        connection: rusqlite::Connection,
        in_transaction: bool,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Value {
    Null,
    Integer(i64),
    Text(String),
    Bytes(Vec<u8>),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Row(Vec<Value>);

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

impl From<DatabaseFailure> for String {
    fn from(failure: DatabaseFailure) -> Self {
        failure.0
    }
}

impl Database {
    pub(crate) fn open(backend: &Backend) -> Result<Self, DatabaseFailure> {
        match backend {
            Backend::Sqlite { path } => {
                let connection = rusqlite::Connection::open(path)?;
                connection.busy_timeout(SQLITE_BUSY_TIMEOUT)?;
                Ok(Self::Sqlite {
                    connection,
                    in_transaction: false,
                })
            }
        }
    }

    pub(crate) fn sqlite_connection(&self) -> Option<&rusqlite::Connection> {
        match self {
            Self::Sqlite { connection, .. } => Some(connection),
        }
    }

    pub(crate) fn execute(&mut self, sql: &str, values: &[Value]) -> Result<u64, DatabaseFailure> {
        match self {
            Self::Sqlite { connection, .. } => {
                let changed = connection.execute(sql, rusqlite::params_from_iter(values))?;
                Ok(changed as u64)
            }
        }
    }

    pub(crate) fn execute_batch(&mut self, sql: &str) -> Result<(), DatabaseFailure> {
        match self {
            Self::Sqlite { connection, .. } => Ok(connection.execute_batch(sql)?),
        }
    }

    pub(crate) fn query(
        &mut self,
        sql: &str,
        values: &[Value],
    ) -> Result<Vec<Row>, DatabaseFailure> {
        match self {
            Self::Sqlite { connection, .. } => {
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

    pub(crate) fn transaction<T, E: From<DatabaseFailure>>(
        &mut self,
        work: impl FnOnce(&mut Database) -> Result<T, E>,
    ) -> Result<T, E> {
        if self.in_transaction() {
            return Err(DatabaseFailure::new("Nested transactions are not supported").into());
        }
        self.execute_batch("BEGIN")?;
        self.set_in_transaction(true);
        let outcome = work(self);
        self.set_in_transaction(false);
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

    fn in_transaction(&self) -> bool {
        match self {
            Self::Sqlite { in_transaction, .. } => *in_transaction,
        }
    }

    fn set_in_transaction(&mut self, active: bool) {
        match self {
            Self::Sqlite { in_transaction, .. } => *in_transaction = active,
        }
    }
}

impl Row {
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
