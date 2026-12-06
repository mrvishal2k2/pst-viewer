import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { AddressDetails } from "./Address";
import { ExportDialog } from "./ExportDialog";

afterEach(cleanup);

function addresses(count: number): string[] {
  return Array.from(
    { length: count },
    (_, index) => `Person ${index + 1} <person${index + 1}@example.com>`,
  );
}

describe("AddressDetails", () => {
  it("shows every address when the list is short, with no toggle", () => {
    render(<AddressDetails values={addresses(3)} />);
    expect(screen.getByText("Person 1")).toBeInTheDocument();
    expect(screen.getByText("Person 2")).toBeInTheDocument();
    expect(screen.getByText("Person 3")).toBeInTheDocument();
    expect(screen.queryByRole("button")).not.toBeInTheDocument();
  });

  it("renders each address on its own so 2-4 recipients are all visible", () => {
    const { container } = render(<AddressDetails values={addresses(4)} />);
    // One element per address, not a single clipped line.
    expect(container.querySelectorAll(".address-item")).toHaveLength(4);
    expect(container.querySelectorAll(".address-email")).toHaveLength(4);
  });

  it("expands a long list instead of dead-ending at +N", () => {
    render(<AddressDetails values={addresses(400)} collapsedLimit={4} />);
    expect(screen.getByText("Person 4")).toBeInTheDocument();
    expect(screen.queryByText("Person 5")).not.toBeInTheDocument();

    const toggle = screen.getByRole("button", { name: "+396 more" });
    expect(toggle).toHaveAttribute("aria-expanded", "false");

    fireEvent.click(toggle);
    expect(toggle).toHaveAttribute("aria-expanded", "true");
    expect(screen.getByText("Person 5")).toBeInTheDocument();
    expect(screen.getByText("Person 400")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Show less" })).toBeInTheDocument();
  });

  it("falls back to undisclosed recipients for an empty list", () => {
    render(<AddressDetails values={[]} />);
    expect(screen.getByText("undisclosed recipients")).toBeInTheDocument();
  });

  it("reveals collapsed recipients on beforeprint and hides them again on afterprint", () => {
    render(<AddressDetails values={addresses(8)} collapsedLimit={3} />);
    expect(screen.queryByText("Person 8")).not.toBeInTheDocument();
    fireEvent(window, new Event("beforeprint"));
    expect(screen.getByText("Person 8")).toBeInTheDocument();
    fireEvent(window, new Event("afterprint"));
    expect(screen.queryByText("Person 8")).not.toBeInTheDocument();
  });
});

describe("ExportDialog", () => {
  it("closes on Escape even though it stops the event from bubbling", () => {
    const onClose = vi.fn();
    render(
      <ExportDialog summary="12 items" params={{ kind: "appointment" }} formats={["csv"]} onClose={onClose} />,
    );
    const dialog = screen.getByRole("dialog");
    fireEvent.keyDown(dialog, { key: "Escape" });
    expect(onClose).toHaveBeenCalled();
  });
});
