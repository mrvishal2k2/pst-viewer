import { MailIcon } from "./Icons";

interface Props {
  title: string;
  description: string;
  action?: { label: string; onClick: () => void };
}

export function EmptyState({ title, description, action }: Props) {
  return (
    <div className="empty-state">
      <div className="empty-state-head">
        <MailIcon size={20} className="empty-state-glyph" />
        <h1>{title}</h1>
      </div>
      <p>{description}</p>
      {action ? (
        <button type="button" className="button primary" onClick={action.onClick}>
          {action.label}
        </button>
      ) : null}
    </div>
  );
}
