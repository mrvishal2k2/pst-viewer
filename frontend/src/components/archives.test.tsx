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
