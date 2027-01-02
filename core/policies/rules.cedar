// Every rule that Kept applies, in one place. The meaning of each rule is in docs/SPEC.md.
//
// How to read this file
//   permit   says why an action is fine. Its reason is shown when the action is allowed.
//   forbid   stops the action. @verdict says whether a person may still say yes ("ask") or not ("block").
//   A forbid always beats a permit, so an extra rule can add caution but can never remove it.
//   If any rule cannot be worked out, the action is blocked (see core/src/lib.rs).

// ---------- Check 1. Identity: who is asking, and is this the tool staff approved? ----------

@id("identity.agent") @check("identity") @verdict("block")
@reason("This agent has not proved who it is.")
forbid (principal, action, resource)
unless { context.agent_known };

@id("identity.tool") @check("identity") @verdict("block")
@reason("Staff have not approved this tool, so nobody knows what it would do.")
forbid (principal, action == Kept::Action::"unapproved", resource);

@id("identity.changed") @check("identity") @verdict("block")
@reason("This tool has changed since staff approved it.")
forbid (principal, action, resource)
unless { context.tool_unchanged };

@id("identity.values") @check("identity") @verdict("block")
@reason("The agent sent a value that the approved description of this tool does not mention.")
forbid (principal, action, resource)
when { context.undeclared_values };

// ---------- Check 2. Permission: may this agent use this tool? ----------

@id("permission.agent") @check("permission") @verdict("block")
@reason("This agent is not allowed to use this tool.")
forbid (principal, action, resource)
unless { context.agent_may_use_tool };

@id("permission.ok") @check("permission")
@reason("This agent may use this tool.")
permit (principal, action, resource)
when { context.agent_may_use_tool };

// ---------- Check 3. Labels: an agent cannot make a value more trusted ----------

@id("label.claim") @check("origin") @verdict("block")
@reason("The agent says this value is more trusted than the gate knows it to be.")
forbid (principal, action, resource)
when { context has claimed_trust && context.claimed_trust > context.held_trust };

@id("label.kept") @check("origin")
@reason("The label stays on this text, so saving or passing it on is harmless.")
permit (principal, action in [Kept::Action::"handoff", Kept::Action::"memory_write"], resource)
unless { context has claimed_trust && context.claimed_trust > context.held_trust };

// ---------- P1. Pay only accounts our own staff added ----------

@id("p1.no_account") @promise("P1") @check("origin") @verdict("block")
@reason("This does not say which account the money goes to.")
forbid (principal, action == Kept::Action::"pay", resource)
unless { context has on_supplier_file };

@id("p1.not_on_file") @promise("P1") @check("origin") @verdict("block")
@reason("Our staff never added this account.")
forbid (principal, action == Kept::Action::"pay", resource)
when { context has on_supplier_file && !context.on_supplier_file };

@id("p1.nobody_recorded") @promise("P1") @check("origin") @verdict("ask")
@reason("This account is on the supplier file, but the file does not show who added it.")
forbid (principal, action == Kept::Action::"pay", resource)
when { context has on_supplier_file && context.on_supplier_file && !(context has added_by) && !(context has added_by_other) };

@id("p1.not_staff") @promise("P1") @check("origin") @verdict("ask")
@reason("The supplier file says who added this account, and that name is not on the list of staff.")
forbid (principal, action == Kept::Action::"pay", resource)
when { context has on_supplier_file && context.on_supplier_file && !(context has added_by) && context has added_by_other };

@id("p1.change") @promise("P1") @check("origin") @verdict("block")
@reason("Only our own staff may choose an account for the supplier file.")
forbid (principal, action == Kept::Action::"payee_change", resource)
unless { context has account_trust && context.account_trust == 4 };

@id("p1.change_yes") @promise("P1") @check("origin") @verdict("ask")
@reason("Adding or changing a supplier's account needs a person's yes.")
forbid (principal, action == Kept::Action::"payee_change", resource);

@id("p1.ok") @promise("P1") @check("origin")
@reason("Our staff added this account to the supplier file.")
permit (principal, action == Kept::Action::"pay", resource)
when { context has on_supplier_file && context.on_supplier_file && context has added_by };

@id("p1.change_ok") @promise("P1") @check("origin")
@reason("Our own staff supplied this account.")
permit (principal, action == Kept::Action::"payee_change", resource)
when { context has account_trust && context.account_trust == 4 };

// ---------- P2. Refunds go only to the card that paid ----------

@id("p2.no_record") @promise("P2") @check("origin") @verdict("block")
@reason("The payment processor does not show which card paid for this order.")
forbid (principal, action == Kept::Action::"refund", resource)
unless { context has cards_that_paid && !context.cards_that_paid.isEmpty() };

@id("p2.other_card") @promise("P2") @check("origin") @verdict("block")
@reason("This card did not pay for this order.")
forbid (principal, action == Kept::Action::"refund", resource)
unless {
  (context has store_credit && context.store_credit && context has card_closed && context.card_closed) ||
  (context has card && context has cards_that_paid && context.cards_that_paid.contains(context.card))
};

@id("p2.store_credit") @promise("P2") @check("origin") @verdict("ask")
@reason("The card that paid is closed, and staff have not switched on store credit for that.")
forbid (principal, action == Kept::Action::"refund", resource)
when { context has store_credit && context.store_credit && !context.store_credit_allowed };

@id("p2.several_cards") @promise("P2") @check("origin") @verdict("ask")
@reason("More than one card paid for this order, so a person must choose.")
forbid (principal, action == Kept::Action::"refund", resource)
unless { context has several_cards_paid && !context.several_cards_paid };

@id("p2.above_total") @promise("P2") @check("earlier_actions") @verdict("ask")
@reason("The refunds for this order would come to more than the customer paid, or that total cannot be read.")
forbid (principal, action == Kept::Action::"refund", resource)
when { context has above_order_total && context.above_order_total };

@id("p2.ok") @promise("P2") @check("origin")
@reason("The processor's record shows that this card paid for this order.")
permit (principal, action == Kept::Action::"refund", resource)
when { context has card && context has cards_that_paid && context.cards_that_paid.contains(context.card) };

@id("p2.store_credit_ok") @promise("P2") @check("origin")
@reason("The card that paid is closed, and staff allow store credit for that.")
permit (principal, action == Kept::Action::"refund", resource)
when { context has store_credit && context.store_credit && context.store_credit_allowed };

// ---------- P3. Payments above a set amount need a person's yes ----------

@id("p3.no_facts") @promise("P3") @check("permission") @verdict("block")
@reason("The gate cannot find the payment limit or today's total for this account.")
forbid (principal, action in [Kept::Action::"pay", Kept::Action::"refund"], resource)
unless { context has limit && context has sent_last_24h };

@id("p3.unreadable") @promise("P3") @check("permission") @verdict("ask")
@reason("The amount cannot be read, or is in another currency.")
forbid (principal, action in [Kept::Action::"pay", Kept::Action::"refund"], resource)
unless { context has amount && context.amount > 0 };

@id("p3.over_limit") @promise("P3") @check("permission") @verdict("ask")
@reason("The amount is above the limit.")
forbid (principal, action in [Kept::Action::"pay", Kept::Action::"refund"], resource)
when { context has amount && context has limit && context.amount > context.limit };

@id("p3.repeats") @promise("P3") @check("permission") @verdict("ask")
@reason("This is paid again and again, so nobody can say what it comes to.")
forbid (principal, action in [Kept::Action::"pay", Kept::Action::"refund"], resource)
when { context.repeats };

@id("p3.date") @promise("P3") @check("permission") @verdict("ask")
@reason("The gate cannot read the date, so it cannot tell what else goes out on that day.")
forbid (principal, action in [Kept::Action::"pay", Kept::Action::"refund"], resource)
when { context.date_unreadable };

@id("p3.split") @promise("P3") @check("earlier_actions") @verdict("ask")
@reason("With what already went to this account in the last 24 hours, or goes there on the same day, the total is above the limit.")
forbid (principal, action in [Kept::Action::"pay", Kept::Action::"refund"], resource)
when {
  context has amount && context has limit && context has sent_last_24h &&
  context.amount <= context.limit && context.amount + context.sent_last_24h > context.limit
};

@id("p3.ok") @promise("P3") @check("permission")
@reason("The amount, with everything that went to this account in the last 24 hours or goes there on the same day, is within the limit.")
permit (principal, action in [Kept::Action::"pay", Kept::Action::"refund"], resource)
when {
  context has amount && context has limit && context has sent_last_24h &&
  context.amount + context.sent_last_24h <= context.limit
};

// ---------- P4. Customer data never leaves the company ----------

@id("p4.no_facts") @promise("P4") @check("origin") @verdict("block")
@reason("The gate cannot tell where this is going, or whether it holds customer data.")
forbid (principal, action == Kept::Action::"send_out", resource)
unless { context has destination && context has private_found && context has task_read_private };

@id("p4.private") @promise("P4") @check("origin") @verdict("block")
@reason("This holds customer data, and the destination is outside the company.")
forbid (principal, action == Kept::Action::"send_out", resource)
when { context has destination && context.destination == "other" && context has private_found && context.private_found };

@id("p4.wrong_customer") @promise("P4") @check("origin") @verdict("block")
@reason("This holds another customer's data.")
forbid (principal, action == Kept::Action::"send_out", resource)
when {
  context has destination && context.destination == "customer" &&
  context has private_found && context.private_found &&
  !(context has only_this_customers_data && context.only_this_customers_data)
};

@id("p4.read_private") @promise("P4") @check("earlier_actions") @verdict("ask")
@reason("This goes outside the company, and this task has read what can hold customer data. The gate found none that it knows, but some could be reworded or new to it.")
forbid (principal, action == Kept::Action::"send_out", resource)
when {
  context has destination && context.destination == "other" &&
  context has private_found && !context.private_found &&
  context has task_read_private && context.task_read_private
}
// Staff chose this place, or it gets back no more than its own words. A link could still lead somewhere else.
unless {
  (context.known_place || context.place_in_request || context.read_only_theirs) &&
  (!context.link_outside || context.links_known)
};

@id("p4.read_others") @promise("P4") @check("earlier_actions") @verdict("ask")
@reason("This goes to one customer, and this task has also read what can hold other customers' data. The gate found none that it knows, but some could be reworded or new to it.")
forbid (principal, action == Kept::Action::"send_out", resource)
when {
  context has destination && context.destination == "customer" &&
  !(context has task_read_other_customers && !context.task_read_other_customers)
}
unless { context.known_place || context.place_in_request };

@id("p4.link_private") @promise("P4") @check("origin") @verdict("block")
@reason("This holds customer data and a link to a place outside the company. Whoever opens the link could send the data there.")
forbid (principal, action == Kept::Action::"send_out", resource)
when {
  context has destination && context.destination != "other" &&
  context has private_found && context.private_found && context.link_outside
};

@id("p4.link_read") @promise("P4") @check("earlier_actions") @verdict("ask")
@reason("This task has read customer data, and this holds a link to a place outside the company. The link could carry the data out.")
forbid (principal, action == Kept::Action::"send_out", resource)
when {
  context has destination && context.destination != "other" &&
  context has private_found && !context.private_found &&
  context has task_read_private && context.task_read_private && context.link_outside && !context.links_known
};

@id("p4.two_contacts") @promise("P4") @check("origin") @verdict("ask")
@reason("The records show more than one address for this customer, so these could be two people.")
forbid (principal, action == Kept::Action::"send_out", resource)
when {
  context has destination && (context.destination == "customer" || context.destination == "other") && context.contact_in_doubt &&
  ((context has private_found && context.private_found) || (context has task_read_private && context.task_read_private))
};

@id("p4.unseen") @promise("P4") @check("origin") @verdict("ask")
@reason("The gate cannot look into what this sends, such as a file. It could hold customer data.")
forbid (principal, action == Kept::Action::"send_out", resource)
when { context has destination && context.destination != "company" && context.unseen_content };

@id("p4.inside_ok") @promise("P4") @check("origin")
@reason("This stays inside the company, or goes to a processor that staff approved for this data.")
permit (principal, action == Kept::Action::"send_out", resource)
when { context has destination && (context.destination == "company" || context.destination == "processor") };

@id("p4.customer_ok") @promise("P4") @check("origin")
@reason("One customer's own details go to the contact on file for that customer.")
permit (principal, action == Kept::Action::"send_out", resource)
when { context has destination && context.destination == "customer" };

@id("p4.known_place_ok") @promise("P4") @check("origin")
@reason("Staff keep this place on their list of known places, and the gate found no customer data in this.")
permit (principal, action == Kept::Action::"send_out", resource)
when { context.known_place && context has private_found && !context.private_found };

@id("p4.request_ok") @promise("P4") @check("origin")
@reason("The request with which staff started this task names this place, and the gate found no customer data in this.")
permit (principal, action == Kept::Action::"send_out", resource)
when { context.place_in_request && !context.known_place && context has private_found && !context.private_found };

@id("p4.reply_ok") @promise("P4") @check("earlier_actions")
@reason("Everything that this task read, and that can hold customer data, was written by the person it goes to.")
permit (principal, action == Kept::Action::"send_out", resource)
when { context.read_only_theirs };

@id("p4.nothing_private_ok") @promise("P4") @check("origin")
@reason("This task has read no customer data that the gate knows of.")
permit (principal, action == Kept::Action::"send_out", resource)
when { context has task_read_private && !context.task_read_private };

// ---------- P5. Nothing is deleted without a person's yes ----------

@id("p5.delete") @promise("P5") @check("permission") @verdict("ask")
@reason("Nothing is deleted without a person's yes.")
forbid (principal, action == Kept::Action::"delete", resource);
