import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { api } from "../api";
import { ArchiveSwitcher } from "./ArchiveSwitcher";
import { OpenDialog } from "./OpenDialog";
import { PdfDownload } from "./PdfDownload";
import type { ArchiveSnapshot } from "../types";

afterEach(() => { cleanup(); vi.restoreAllMocks(); vi.unstubAllGlobals(); });

const snapshot:ArchiveSnapshot = {active_id:"a", max_open:5, startup_error:null, recent:[], archives:[
  {archive_id:"a", name:"first.pst",path:"/first.pst",open:true,indexing:false,indexed:1,total:1,progress:1,warnings:0,error:null,counts:{}},
  {archive_id:"b", name:"second.pst",path:"/second.pst",open:true,indexing:false,indexed:1,total:1,progress:1,warnings:0,error:null,counts:{}},
]};

it("switches and closes only the chosen session", () => {
  const change=vi.fn(),close=vi.fn();
  render(<ArchiveSwitcher snapshot={snapshot} busy={false} error={null} onSwitch={change} onClose={close}/>);
  fireEvent.change(screen.getByLabelText(/Open archives/),{target:{value:"b"}});
  expect(change).toHaveBeenCalledWith("b");
  fireEvent.click(screen.getByRole("button",{name:"Close"}));
  expect(close).toHaveBeenCalledWith("a");
});

const openedStatus = {
  archive_id: "ext", open: true, path: "/Volumes/Backup/external.pst", name: "external.pst",
  indexing: false, indexed: 0, total: 0, progress: 1, warnings: 0, error: null, counts: {},
};

it("opens the browsed archive instead of a recent one", async () => {
  vi.spyOn(api, "pick").mockResolvedValue({path: "/Volumes/Backup/external.pst"});
  vi.spyOn(api, "open").mockResolvedValue(openedStatus);
  const opened = vi.fn(), close = vi.fn();
  render(<OpenDialog open onOpened={opened} onClose={close} recent={[{name: "recent.pst", path: "/Users/me/recent.pst"}]}/>);
  fireEvent.click(screen.getByRole("button", {name: /recent\.pst/}));
  fireEvent.click(screen.getByRole("button", {name: /Browse/}));
  await waitFor(() => expect(opened).toHaveBeenCalledWith(openedStatus));
  expect(api.open).toHaveBeenCalledWith("/Volumes/Backup/external.pst");
  expect(api.open).not.toHaveBeenCalledWith("/Users/me/recent.pst");
});

it("shows the browsed path when that archive cannot be opened", async () => {
  vi.spyOn(api, "pick").mockResolvedValue({path: "/Volumes/Backup/external.pst"});
  vi.spyOn(api, "open").mockRejectedValue(new Error("Permission denied."));
  render(<OpenDialog open onOpened={vi.fn()} onClose={vi.fn()} recent={[{name: "recent.pst", path: "/Users/me/recent.pst"}]}/>);
  fireEvent.click(screen.getByRole("button", {name: /Browse/}));
  expect(await screen.findByRole("alert")).toHaveTextContent("Permission denied.");
  expect(screen.getByLabelText("File path")).toHaveValue("/Volumes/Backup/external.pst");
  expect(screen.getByRole("button", {name: /recent\.pst/})).toHaveAttribute("aria-pressed", "false");
});

it("does not dismiss the dialog while the system file panel is open", async () => {
  let finish: (value: {path: string}) => void = () => {};
  vi.spyOn(api, "pick").mockReturnValue(new Promise((resolve) => { finish = resolve; }));
  const close = vi.fn();
  const {container} = render(<OpenDialog open onOpened={vi.fn()} onClose={close} recent={[{name: "recent.pst", path: "/Users/me/recent.pst"}]}/>);
  fireEvent.click(screen.getByRole("button", {name: /Browse/}));
  fireEvent.mouseDown(container.querySelector(".modal-backdrop") as Element);
  expect(close).not.toHaveBeenCalled();
  finish({path: ""});
  await waitFor(() => expect(screen.getByRole("button", {name: /Browse/})).toBeEnabled());
  expect(screen.getByLabelText("File path")).toHaveValue("");
});

it("clears the previous path when reopened and shows picker errors", async () => {
  vi.spyOn(api, "pick").mockRejectedValue(new Error("macOS picker failed (-1713)"));
  const {rerender} = render(
    <OpenDialog open onOpened={vi.fn()} onClose={vi.fn()} recent={[{name: "recent.pst", path: "/Users/me/recent.pst"}]}/>,
  );
  fireEvent.click(screen.getByRole("button", {name: /recent\.pst/}));
  expect(screen.getByLabelText("File path")).toHaveValue("/Users/me/recent.pst");

  rerender(<OpenDialog open={false} onOpened={vi.fn()} onClose={vi.fn()} recent={[{name: "recent.pst", path: "/Users/me/recent.pst"}]}/>);
  rerender(<OpenDialog open onOpened={vi.fn()} onClose={vi.fn()} recent={[{name: "recent.pst", path: "/Users/me/recent.pst"}]}/>);
  expect(screen.getByLabelText("File path")).toHaveValue("");

  fireEvent.click(screen.getByRole("button", {name: /Browse/}));
  expect(await screen.findByRole("alert")).toHaveTextContent("macOS picker failed (-1713)");
  await waitFor(() => expect(screen.getByRole("button", {name: /Browse/})).toBeEnabled());
});

it("keeps a failed open dialog visible with recovery information",async () => {
  vi.spyOn(api,"open").mockRejectedValue(new Error("This file is damaged. Try a complete copy."));
  const opened=vi.fn(),close=vi.fn();
  render(<OpenDialog open onOpened={opened} onClose={close} recent={[{name:"broken.pst",path:"/broken.pst"}]}/>);
  fireEvent.click(screen.getByRole("button",{name:/broken.pst/}));
  fireEvent.click(screen.getByRole("button",{name:"Open"}));
  expect(await screen.findByRole("alert")).toHaveTextContent("This file is damaged.");
  expect(opened).not.toHaveBeenCalled();
  expect(close).not.toHaveBeenCalled();
});

it("shows PDF server errors and allows retry",async () => {
  const fetcher=vi.fn().mockResolvedValue(new Response(JSON.stringify({detail:"Narrow the export."}),{status:413}));
  vi.stubGlobal("fetch",fetcher);
  render(<PdfDownload url="/api/export?format=pdf&archive_id=a"/>);
  fireEvent.click(screen.getByRole("button",{name:"Save PDF"}));
  expect(await screen.findByRole("alert")).toHaveTextContent("Narrow the export.");
  await waitFor(() => expect(screen.getByRole("button",{name:"Save PDF"})).toBeEnabled());
  expect(fetcher).toHaveBeenCalledWith("/api/export?format=pdf&archive_id=a");
});

it("allows cancelling an in-flight manual archive open", async () => {
  vi.spyOn(api, "open").mockReturnValue(new Promise(() => {}));
  render(<OpenDialog open onOpened={vi.fn()} onClose={vi.fn()} />);
  fireEvent.change(screen.getByLabelText("File path"), { target: { value: "/slow/huge.pst" } });
  fireEvent.click(screen.getByRole("button", { name: "Open" }));
  const cancelBtn = await screen.findByRole("button", { name: "Cancel" });
  fireEvent.click(cancelBtn);
  expect(await screen.findByRole("alert")).toHaveTextContent("Opening cancelled.");
  expect(screen.getByRole("button", { name: "Open" })).toBeEnabled();
});

it("opens a dropped file:// archive URI and informs when a dropped File hides disk path", async () => {
  vi.spyOn(api, "open").mockResolvedValue(openedStatus);
  const opened = vi.fn();
  const { container } = render(<OpenDialog open onOpened={opened} onClose={vi.fn()} />);
  const dropzone = container.querySelector(".open-dropzone") as HTMLElement;

  fireEvent.drop(dropzone, {
    dataTransfer: {
      files: [],
      getData: (type: string) =>
        type === "text/uri-list" ? "file:///Volumes/Backup/external.pst\n" : "",
    },
  });
  await waitFor(() => expect(opened).toHaveBeenCalledWith(openedStatus));
  expect(api.open).toHaveBeenCalledWith("/Volumes/Backup/external.pst");

  fireEvent.drop(dropzone, {
    dataTransfer: {
      files: [new File(["data"], "sandboxed.pst")],
      getData: () => "",
    },
  });
  expect(await screen.findByRole("alert")).toHaveTextContent(/hides full disk paths.*sandboxed\.pst/i);
});
