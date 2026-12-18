"""Additional native-call ABI checks used by automatic local adaptation."""
import re

from capstone import Cs, CS_ARCH_X86, CS_MODE_64
from capstone.x86_const import X86_OP_IMM, X86_OP_MEM, X86_REG_RIP
from evidence import require
from layouts import (GUARD_DISPATCH, GUARD_DISPATCH_FUNCTION, HOST_SYMBOLS,
                     function_evidence, instruction_record, match_instruction_template)


def decoded_leaf(image, rva, size, label, logs):
    decoder = Cs(CS_ARCH_X86, CS_MODE_64)
    decoder.detail = True
    code = list(decoder.disasm(image.bytes(rva, size), rva))
    require(sum(ins.size for ins in code) == size, "Incomplete bounded leaf: " + label)
    logs.append({"module_role": image.role, "symbol": label, "rva": rva,
                 "instructions": [instruction_record(ins) for ins in code]})
    return code


def dispatcher(image, call, logs):
    require(call.mnemonic == "call" and len(call.operands) == 1
            and call.operands[0].type == X86_OP_IMM, "Native getter has an unknown call ABI")
    target = call.operands[0].imm
    named = image.exact(GUARD_DISPATCH_FUNCTION)
    if target == named:
        return target
    if image.bytes(target, 1) == b"\xe9":
        code = decoded_leaf(image, target, 5, "CFG dispatcher jump", logs)
        require(len(code) == 1 and code[0].mnemonic == "jmp" and code[0].operands[0].type == X86_OP_IMM,
                "Unknown native dispatcher jump")
        require(code[0].operands[0].imm == named, "Native call jumps to an unrelated function")
        return target
    code = decoded_leaf(image, target, 6, "CFG dispatcher import jump", logs)
    require(len(code) == 1 and code[0].mnemonic == "jmp" and len(code[0].operands) == 1,
            "Unknown native dispatcher import jump")
    operand = code[0].operands[0]
    require(operand.type == X86_OP_MEM
            and operand.mem.base == X86_REG_RIP and operand.mem.index == 0
            and code[0].address + code[0].size + operand.mem.disp == image.exact(GUARD_DISPATCH),
            "Native call does not reach the exact CFG dispatcher")
    return target


def member(operand, register, base):
    result = re.fullmatch(register + r", (?:qword ptr )?\[" + base + r" \+ (0x[0-9a-f]+)\]", operand)
    require(result is not None, "Native getter has an unknown field or vtable operand")
    value = int(result.group(1), 16)
    require(8 <= value <= 4096 and value % 8 == 0, "Native field or vtable slot exceeds bounds")
    return value


def shared_copy(image, logs):
    name = "??0?$shared_ptr@VTaskbarHost@@@std@@QEAA@AEBV01@@Z"
    rva = image.exact(name)
    # MOV with a zero immediate takes three more bytes per store than AND.
    uses_mov = image.bytes(rva, 3) == b"\x48\xc7\x01"
    clear = "mov" if uses_mov else "and"
    code = decoded_leaf(image, rva, 46 if uses_mov else 40, name, logs)
    match_instruction_template(code, f"""
{clear} qword ptr [rcx], 0
{clear} qword ptr [rcx + 8], 0
mov rax, qword ptr [rdx + 8]
test rax, rax
je @copy
lock inc dword ptr [rax + 8]
@copy
mov rax, qword ptr [rdx]
mov qword ptr [rcx], rax
mov rax, qword ptr [rdx + 8]
mov qword ptr [rcx + 8], rax
mov rax, rcx
ret
""", {})
    return rva


def owner_getter(image, role, slot, logs):
    owner, interface = ("TrayUI", "ITrayComponentHost") if role == "primary_host" else ("CSecondaryTray", "ISecondaryTray")
    name = "?GetTaskbarHost@" + owner + "@@UEBA?AV?$shared_ptr@VTaskbarHost@@@std@@XZ"
    rva = image.exact(name)
    table = image.exact("??_7" + owner + "@@6B" + interface + "@@@")
    require(image.pointer(table + slot) == rva, "Virtual host getter does not match its exact symbol")
    bounds = [item.struct for item in getattr(image.pe, "DIRECTORY_ENTRY_EXCEPTION", [])
              if item.struct.BeginAddress == rva]
    if bounds:
        _rva, code = function_evidence(image, name, logs)
        require(len(code) == 8, "Unknown shared host getter body")
        member(code[2].op_str, "rdx", "rcx")
        match_instruction_template(code, f"""
sub rsp, 0x28
mov r8, rdx
lea {code[2].op_str}
mov rcx, r8
call $copy
mov rax, r8
add rsp, 0x28
ret
""", {"copy": shared_copy(image, logs)})
        return
    # The inlined shared_ptr copy is a leaf without .pdata. Its complete
    # twelve-instruction template supplies the boundary and ownership proof.
    decoder = Cs(CS_ARCH_X86, CS_MODE_64)
    decoder.detail = True
    code = []
    for ins in decoder.disasm(image.bytes(rva, 96), rva):
        code.append(ins)
        if ins.mnemonic == "ret":
            break
    require(len(code) == 12, "Unknown inline shared host getter")
    field = member(code[6].op_str, "rax", "rcx")
    require(member(code[8].op_str, "rax", "rcx") == field + 8,
            "Shared host pointer and control block are not adjacent")
    # Some builds load the control block before clearing the output. Match
    # both complete prefixes and bind both loads to the same adjacent field.
    control = f"mov rax, qword ptr [rcx + {hex(field + 8)}]"
    if code[0].mnemonic == "mov":
        prefix = f"""{control}
mov qword ptr [rdx], 0
mov qword ptr [rdx + 8], 0"""
    else:
        prefix = f"""
and qword ptr [rdx], 0
and qword ptr [rdx + 8], 0
{control}"""
    match_instruction_template(code, f"""{prefix}
test rax, rax
je @copy
lock inc dword ptr [rax + 8]
@copy
mov rax, qword ptr [rcx + {hex(field)}]
mov qword ptr [rdx], rax
{control}
mov qword ptr [rdx + 8], rax
mov rax, rdx
ret
""", {})
    logs.append({"module_role": image.role, "symbol": name, "rva": rva,
                 "instructions": [instruction_record(ins) for ins in code]})


def validate_release(image, code, logs):
    """Prove the two reference-count transitions across every bounded path.

    Optimized direct destructor calls are accepted only on the branch proving
    equality with the selected virtual entry. No destructor address is guessed.
    """
    require(1 <= len(code) <= 128, "Reference-count body exceeds analysis limit")
    indices = {ins.address: index for index, ins in enumerate(code)}
    require(len(indices) == len(code), "Ambiguous reference-count instructions")
    initial = {"rcx": "control", "rbx": None, "rax": None, "eax": None,
               "stack": 0, "saved": False, "compare": None, "equal": None,
               "strong": None, "weak": None, "strong_changes": 0, "weak_changes": 0,
               "destroy": 0, "delete": 0}
    pending, visited, terminals = [(0, initial, frozenset())], set(), 0
    while pending:
        index, state, path = pending.pop()
        require(index in range(len(code)), "Reference-count path exits its function")
        key = (index, tuple(sorted(state.items())))
        require(key not in path, "Reference-count control flow contains a cycle")
        if key in visited:
            continue
        path = path | {key}
        visited.add(key)
        require(len(visited) <= 1024, "Reference-count control-flow limit exceeded")
        ins = code[index]
        mnemonic, operand = ins.mnemonic, ins.op_str
        state = state.copy()
        next_index = index + 1

        if mnemonic in ("je", "jne"):
            require(state["compare"] is not None and ins.operands[0].type == X86_OP_IMM,
                    "Reference-count branch lacks a verified comparison")
            target = indices.get(ins.operands[0].imm)
            require(target is not None, "Reference-count branch leaves its bounded body")
            for equal in (False, True):
                branch = state.copy()
                comparison, value = branch["compare"]
                if comparison in ("strong", "weak"):
                    branch[comparison] = equal
                else:
                    branch["equal"] = value if equal else None
                branch["compare"] = None
                taken = equal if mnemonic == "je" else not equal
                pending.append((target if taken else next_index, branch, path))
            continue
        if mnemonic == "jmp" and ins.operands[0].type == X86_OP_IMM:
            target = indices.get(ins.operands[0].imm)
            require(target is not None, "Reference-count jump leaves its bounded body")
            pending.append((target, state, path))
            continue
        if mnemonic == "push" and operand == "rbx":
            require(not state["saved"] and state["stack"] == 0, "Unexpected reference-count prologue")
            state.update(saved=True, stack=-8)
        elif mnemonic == "pop" and operand == "rbx":
            require(state["saved"] and state["stack"] == -8, "Unbalanced reference-count epilogue")
            state.update(saved=False, stack=0, rbx=None)
        elif mnemonic in ("sub", "add") and operand == "rsp, 0x20":
            state["stack"] += -32 if mnemonic == "sub" else 32
            state["compare"] = None
        elif mnemonic == "or" and operand == "eax, 0xffffffff":
            state.update(eax="minus_one", rax=None, compare=None, equal=None)
        elif mnemonic == "lock xadd" and operand in ("dword ptr [rcx + 8], eax", "dword ptr [rbx + 0xc], eax"):
            strong = operand == "dword ptr [rcx + 8], eax"
            counter = "strong" if strong else "weak"
            register = "rcx" if strong else "rbx"
            require(state[register] == "control" and state["eax"] == "minus_one"
                    and state[counter + "_changes"] == 0, "Reference-count decrement uses the wrong object or value")
            require(strong or state["strong"] is True and state["destroy"] == 1,
                    "Weak count changes before the owned object was destroyed")
            state[counter + "_changes"] = 1
            state.update(eax=counter, rax=None, compare=None, equal=None)
        elif mnemonic == "cmp" and operand == "eax, 1":
            require(state["eax"] in ("strong", "weak"), "Unknown reference-count result comparison")
            state["compare"] = (state["eax"], None)
        elif mnemonic == "cmp" and operand == "rax, rcx":
            require(state["rax"] in ("destroy", "delete") and isinstance(state["rcx"], int),
                    "Destructor comparison does not use the selected virtual entry")
            state["compare"] = ("function", state["rcx"])
        elif mnemonic == "lea" and operand.startswith("rcx, [rip "):
            memory = ins.operands[1].mem
            require(memory.base == X86_REG_RIP and memory.index == 0, "Unknown destructor address")
            state["rcx"] = ins.address + ins.size + memory.disp
            image.section(state["rcx"], 1, True)
        elif mnemonic == "mov" and operand in ("rbx, rcx", "rcx, rbx"):
            destination, source = operand.split(", ")
            require(destination != "rbx" or state["saved"],
                    "Reference-count body overwrites an unsaved nonvolatile register")
            state[destination] = state[source]
        elif mnemonic == "mov" and operand in ("rax, qword ptr [rcx]", "rax, qword ptr [rbx]"):
            source = "rcx" if "[rcx]" in operand else "rbx"
            require(state[source] == "control", "Reference-count vtable comes from another object")
            state.update(rax="vtable", eax=None, equal=None)
        elif mnemonic == "mov" and operand in ("rax, qword ptr [rax]", "rax, qword ptr [rax + 8]"):
            require(state["rax"] == "vtable", "Reference-count operation uses an unknown vtable")
            state.update(rax="destroy" if operand.endswith("[rax]") else "delete", eax=None, equal=None)
        elif mnemonic == "call":
            require(state["rcx"] == "control" and state["rax"] in ("destroy", "delete")
                    and state["stack"] == -40, "Reference-count call violates its object or stack ABI")
            operation = state["rax"]
            require(ins.operands[0].type == X86_OP_IMM, "Unknown reference-count call target")
            if state["equal"] != ins.operands[0].imm:
                dispatcher(image, ins, logs)
            require(state["strong"] is True and state["destroy"] == (0 if operation == "destroy" else 1)
                    and state[operation] == 0, "Reference-count call duplicates or precedes object ownership")
            require(operation == "destroy" or state["weak"] is True,
                    "Control block deleted while weak references remain")
            state[operation] += 1
            state.update(rcx=None, rax=None, eax=None, compare=None, equal=None)
        elif mnemonic == "ret" and not operand:
            require(state["stack"] == 0 and not state["saved"] and state["strong_changes"] == 1,
                    "Reference-count return has an incomplete decrement or stack")
            expected_destroy = int(state["strong"] is True)
            expected_delete = int(state["weak"] is True)
            require(state["strong"] is not None and state["destroy"] == expected_destroy
                    and state["weak_changes"] == expected_destroy and state["delete"] == expected_delete
                    and (not expected_destroy or state["weak"] is not None),
                    "Reference-count return leaks or duplicates object ownership")
            terminals += 1
            continue
        else:
            raise ValueError("Unknown reference-count instruction: " + mnemonic + " " + operand)
        pending.append((next_index, state, path))
    require(terminals > 0, "Reference-count function has no verified return")


def validate_host_abi(image, host, logs):
    # The XFG recipe already validates both full getters and shared ownership.
    if host.get("element_offset") is None:
        return
    for role, decorated in HOST_SYMBOLS:
        if role not in ("primary_host", "secondary_host"):
            continue
        _rva, code = function_evidence(image, decorated, logs)
        require(len(code) == 11, "Unknown native TaskBand getter body")
        guard = dispatcher(image, code[6], logs)
        field = code[2].op_str
        slot = code[5].op_str
        require(field.startswith("rcx, qword ptr [rcx + 0x") and field.endswith("]"),
                "TaskBand getter does not select its native owner")
        require(slot.startswith("rax, qword ptr [rax + 0x") and slot.endswith("]"),
                "TaskBand getter does not select one virtual getter")
        match_instruction_template(code, f"""
push rbx
sub rsp, 0x20
mov {field}
mov rbx, rdx
mov rax, qword ptr [rcx]
mov {slot}
call $guard
mov rax, rbx
add rsp, 0x20
pop rbx
ret
""", {"guard": guard})
        member(field, "rcx", "rcx")
        owner_getter(image, role, member(slot, "rax", "rax"), logs)
    release_name = dict(HOST_SYMBOLS)["release_host"]
    _rva, release = function_evidence(image, release_name, logs)
    validate_release(image, release, logs)
