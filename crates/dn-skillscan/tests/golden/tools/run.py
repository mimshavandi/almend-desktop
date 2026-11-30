import os, sys
here = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(here, "meta"))
sys.path.insert(0, sys.argv.pop(1))
from skillspector.cli_entry import app
sys.argv[0] = "skillspector"
app()
