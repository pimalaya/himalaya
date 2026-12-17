import glob, os, sys
from google.oauth2 import service_account
from google.auth.transport.requests import Request
key = glob.glob(os.path.expanduser("~/downloads/pimalaya-510315-*.json"))[0]
creds = service_account.Credentials.from_service_account_file(
    key, scopes=["https://mail.google.com/"], subject="google@pimalaya.org")
creds.refresh(Request())
out = sys.argv[1]
fd = os.open(out, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
os.write(fd, creds.token.encode())
os.close(fd)
