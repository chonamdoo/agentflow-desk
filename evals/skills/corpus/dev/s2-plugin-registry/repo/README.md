# plugkit

A tiny plugin registry used by the Acme exporters.

```python
from plugkit.registry import Registry

exporters = Registry()
exporters.register("csv", CsvExporter)
exporter = exporters.get("csv")
```

Run the tests with `python -m pytest`.
