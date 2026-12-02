import { MailIcon } from "./Icons";

interface Props {
  title: string;
  description: string;
  action?: { label: string; onClick: () => void };
}

export function EmptyState({ title, description, action }: Props) {
  return (
    <div className="empty-state">
      <div className="empty-state-icon">
        <MailIcon size={26} />
      </div>
      <h2>{title}</h2>
      <p>{description}</p>
      {action ? (
        <button type="button" className="button primary" onClick={action.onClick}>
          {action.label}
        </button>
      ) : null}
    </div>
  );
}
