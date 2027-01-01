# depgraph

Resolve package requirements against a package index and write lock files.

```
python -m depgraph examples/index.json "web>=2" cli
python -m depgraph examples/index.json "web>=2" cli --lock
```

An index is a JSON object: package name -> version -> list of requirement
strings (`"name"`, `"name>=1.2,<2"`, `"name==1.4"`, `"name!=1.5"`).

Run the tests with `python -m pytest`.
