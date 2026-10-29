# jobsched errors

Every error raised by jobsched is a `SchedulerError` (itself a `ValueError`).

| code | class | raised when |
|---|---|---|
| JS000 | `SchedulerError` | base class; generic scheduling failure |
| JS001 | `InvalidJobError` | a job definition is malformed |
| JS002 | `DuplicateJobError` | two jobs share a name |
| JS003 | `UnknownJobError` | a lookup names a job that does not exist |
| JS004 | `MissingDependencyError` | a job depends on a job that does not exist |
| JS005 | `SpecSyntaxError` | a spec file line does not parse |
| JS006 | `CycleError` | the dependency graph has a cycle (`.cycle` holds the path) |
