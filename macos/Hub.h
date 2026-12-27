#pragma once
#include <stddef.h>
#include <stdbool.h>
#ifdef __OBJC__
#import <QuartzCore/CALayer.h>
#endif
#ifdef __cplusplus
extern "C" {
#endif
char *hub_request(const char *json);
bool hub_valid_chat_target(const char *kind, const char *target);
void hub_free(char *out);
void hub_wake(void (*callback)(void));
int hub_listen(void);
void hub_pet(unsigned char pose, unsigned char frame, unsigned char *rgba);
void hub_pet_clip(unsigned char row, unsigned char tick, unsigned char *rgba);
char *hub_pet_list(void);
char *hub_pet_transfer(const char *path, unsigned char importing);
char *hub_pet_save(const char *name, const char *target, const unsigned char *bytes, size_t count);
size_t hub_pet_atlas(unsigned char *out, size_t capacity);
#ifdef __OBJC__
double hub_material_radius(CALayer *layer, double radius);
#endif
#ifdef __cplusplus
}
#endif
