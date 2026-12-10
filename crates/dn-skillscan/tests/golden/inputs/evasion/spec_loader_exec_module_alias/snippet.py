import importlib.util as iu
spec = iu.module_from_spec(s)
spec.loader.exec_module(mod)
