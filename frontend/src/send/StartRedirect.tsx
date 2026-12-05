/** `/start` (the retired Start print page): open the Send dialog over Fleet. */
import { useEffect } from "react";
import { Navigate } from "react-router-dom";
import { useSend } from "./SendProvider";

export default function StartRedirect() {
  const { openSend } = useSend();
  useEffect(() => openSend(), [openSend]);
  return <Navigate to="/fleet" replace />;
}
