import type { PageDataSnapshot } from "@codeden/contracts/bots";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";
import type { ProjectedSnapshotRow } from "./BotPagesViewer";

export function SnapshotTable({
  columns,
  rows,
  title,
}: {
  columns: PageDataSnapshot["columns"];
  rows: ProjectedSnapshotRow[];
  title: string;
}) {
  return (
    <div className="min-w-0 overflow-hidden rounded-[var(--r-lg)] border border-[var(--line)] bg-[var(--s1)]">
      <Table aria-label={title} className="text-left text-xs">
        <TableHeader className="bg-[var(--sunk)]">
          <TableRow>
            {columns.map((column) => (
              <TableHead scope="col" key={column.key}>
                {column.label}
              </TableHead>
            ))}
          </TableRow>
        </TableHeader>
        <TableBody>
          {rows.map(({ rowKey, row }) => (
            <TableRow key={rowKey}>
              {columns.map((column) => (
                <TableCell key={column.key} className="px-3 py-2">
                  {Object.hasOwn(row, column.key) ? String(row[column.key] ?? "") : ""}
                </TableCell>
              ))}
            </TableRow>
          ))}
          {rows.length === 0 && (
            <TableRow>
              <TableCell colSpan={columns.length} className="text-muted-foreground">
                표시할 행이 없습니다.
              </TableCell>
            </TableRow>
          )}
        </TableBody>
      </Table>
    </div>
  );
}
