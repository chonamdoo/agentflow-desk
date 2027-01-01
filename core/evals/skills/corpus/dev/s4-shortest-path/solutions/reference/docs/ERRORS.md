# routes error codes

Failed service responses carry the `code` of the error class. Codes are
stable: a code is never reused for another meaning.

| code | class | meaning |
|---|---|---|
| `E000` | `RoutesError` | base class, never raised directly |
| `E101` | `GraphFormatError` | an edge list line that does not parse |
| `E102` | `BadWeightError` | a negative or non-finite edge weight |
| `E201` | `UnknownNodeError` | a node name that is not in the graph |
| `E202` | `NoPathError` | two nodes that are not connected |
| `E301` | `BadRequestError` | a request with a missing or unknown field |
| `E901` | `RegistryError` | an operation registered twice |
