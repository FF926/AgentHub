#pragma once
#ifdef __cplusplus
extern "C" {
#endif
char *hub_request(const char *json);
void hub_free(char *out);
void hub_wake(void (*callback)(void));
int hub_listen(void);
#ifdef __cplusplus
}
#endif
