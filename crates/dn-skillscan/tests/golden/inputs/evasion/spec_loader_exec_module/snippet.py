import importlib.util
spec = importlib.util.module_from_spec(s)
spec.loader.exec_module(mod)
