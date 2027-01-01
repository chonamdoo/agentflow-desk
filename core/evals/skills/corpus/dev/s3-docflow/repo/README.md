# docflow

A document review workflow: documents move between states through
role-checked actions; every move is recorded in the document history and
the audit log. Run the tests with `python -m pytest`.

    from docflow.api import new_system
    system = new_system()
    doc = system.store.create("d1", "Style guide", author="ann")
    system.workflow.fire("d1", "submit", ann)
