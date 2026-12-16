#pragma once
#ifdef __cplusplus
extern "C" {
#endif
char *hub_request(const char *json);
void hub_free(char *out);
void hub_wake(void (*callback)(void));
int hub_listen(void);
void hub_pet(unsigned char pose, unsigned char frame, unsigned char *rgba);
#ifdef __cplusplus
}
#endif
