Planning a sync from the laptop to the NAS gives a wrong plan.

```
python -m syncplan.cli examples/local.lst examples/nas.lst --delete
```

currently says to copy all six local files and to delete five NAS files,
although most of them are already on the NAS. The NAS listing was written
by the same `lister` version running on the Windows share. The correct plan
for these two listings is:

```
mkdir   docs/img
mkdir   notes
mkdir   src/util
move    assets/logo.png -> docs/img/logo.png
copy    notes/2025 plan.txt
copy    src/util/strings.py
update  docs/guide.md
delete  old/tmp.txt
3 mkdir, 1 move, 2 copy, 1 update, 1 delete
```

Find out why and fix it, so that `syncplan.plan.plan_sync` (and the command
line) gives this plan, while listings from the laptop keep working as before.
Do not change the listing format or the public functions' signatures.
Commit your change when it works.
