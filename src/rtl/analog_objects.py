"""Bound local parameter objects. Never execute user constructors or methods."""
from mixed_flow import safe_system_call


def check_object(symbol):
    """Check the entire object graph before treating it as a local state node."""
    seen = set()

    def reject(x):
        raise ValueError(f"Unclear object boundary {symbol.hierarchicalPath}: {x}")

    def check_type(t):
        t = t.canonicalType
        if t in seen:
            return
        seen.add(t)
        if not t.isClass or t.baseClass:
            reject(t)
        for item in t:
            if item.kind.name == "ClassProperty":
                if item.lifetime.name != "Automatic":
                    reject(item.name)
                if item.type.isClass:
                    check_type(item.type)
                if item.initializer:
                    item.initializer.visit(check)
            elif item.kind.name == "Subroutine" and item.syntax:
                if (item.isVirtual or item.subroutineKind.name != "Function" or
                        any(a.direction.name != "In" or a.type.isClass for a in item.arguments)):
                    reject(item.name)
                item.body.visit(check)

    def check(x):
        k = x.kind.name
        if k == "NamedValue":
            s = x.symbol
            if s.kind.name in ("Parameter", "EnumValue", "FormalArgument"):
                return
            if s.kind.name in ("Variable", "ClassProperty") and s.lifetime.name == "Automatic":
                return
            reject(s.hierarchicalPath)
        if k == "Call":
            if x.isSystemCall:
                if not safe_system_call(x) and x.subroutineName not in (
                        "$dist_normal", "$dist_uniform", "$random", "$urandom"):
                    reject(x.subroutineName)
            elif not x.thisClass and x.subroutine.name != "new":
                reject(x.subroutine.name)
        if k in ("HierarchicalValue", "Timed", "Wait", "Invalid", "ForkJoin"):
            reject(x.syntax)

    check_type(symbol.type)
